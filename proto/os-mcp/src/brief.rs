//! DESIGN_BRIEF (prepended to render_ui and create_deck) and get_design_guide.
//! The deck topic ends with three worked example decks (en and tr) as JSON.
use crate::deck::{LAYOUTS, LIGHTS, MOVES};
use crate::registry::{arg, object, ok, Outcome, Tool};
use crate::spec;
use crate::tiles::SIZES;
use serde_json::{json, Value};

pub const DESIGN_BRIEF: &str = "\
DESIGN BRIEF - this OS is an instrument in a room with light (Teenage Engineering x Nothing x early-2000s future).
1 One idea per tile/slide: one hero, one support line, details last.
2 Numbers are heroes: Metric/Display/Gauge with a short unit, never inside sentences.
3 NEVER invent numbers. Every value comes from a `source`, a file the user named, or is marked est:true.
4 Ink is grayscale. Red at most ONCE per tile/slide, only for the key datum or a warning.
5 Make visuals, not paragraphs: Pattern, Glyph, Shape, Chart, a dithered image. One bold move per view.
6 Materials: glass for numbers, solid is automatic for prose, ceramic only for today's most important fact.
7 Density: 1x1 = 1 number + 1 line; 2x1 <= 3 metrics; 2x2 <= 6 lines or 1 chart + 1 line.
8 Labels: short nouns. No emoji, no exclamation marks, no filler.
9 Give elements stable `key`s. Prefer live `source` over hardcoded values. The time and date are always live:
  {{clock|time}}, {{clock|day}}, {{clock|date}}, {{ts|ago}}; never type them.
10 Write in the language the last tool result names (LANG: ..). Sound and motion are automatic.
11 After building anything non-trivial, call preview and fix every LINT line and the weakest slides it names.";

pub const TOOLS: &[Tool] = &[Tool {
    name: "get_design_guide",
    describe: || {
        "The full design guide behind the DESIGN BRIEF: topic tile (components, density budgets, materials, red), \
         desktop (how tiles work together) or deck (the two-phase deck flow, moves, layouts, the narrative arc)."
            .into()
    },
    schema: || object(json!({ "topic": { "type": "string", "enum": ["tile", "desktop", "deck"] } }), &["topic"]),
    run: guide,
}];

fn guide(args: &Value) -> Outcome {
    match arg(args, "topic") {
        "tile" => ok(tile_guide()),
        "desktop" => ok(DESKTOP_GUIDE),
        "deck" => ok(deck_guide()),
        other => Err(format!("unknown topic \"{other}\" (tile, desktop, deck)")),
    }
}

fn tile_guide() -> String {
    let budgets: Vec<String> = SIZES.iter().map(|s| format!("{s} {} lines", spec::density_budget(s))).collect();
    format!(
        "TILE GUIDE\n\
         Components (* = required):\n{}\n\
         Density budget (a List/KeyValue/Steps/Timeline item or Table row is a line, a Chart is 5, Image/Pattern/Glyph/\
         Shape 3, Display/Gauge 2, anything else 1): {}.\n\
         Words: at most {} per tile. Labels at most 18 characters, Metric/Display values at most 10.\n\
         Red (one per tile): tone accent|warn|bad, a Gauge or Progress past warn, a Chart highlight, a Timeline now, or \
         one Shape item with accent:true. A second red element is drawn as plain ink.\n\
         Materials: glass by default for numbers; solid is chosen automatically for prose; ceramic is a light slab for \
         today's single most important fact (at most one per six tiles, never on a fast source).\n\
         Numbers: every Metric, Display, Gauge or Chart value comes from a source, a data_file the user named, or carries \
         est:true (drawn with a dot-matrix ~).\n\
         Time: the root {{{{clock}}}} is the local wall clock in every tile, source or not, and turns over with the \
         minute; it is reserved, so a source field named clock is not reachable. {{{{clock|time}}}} 14:32, \
         {{{{clock|day}}}} THU / PER, {{{{clock|date}}}} 3 DEC / 3 ARA (the UI language), bare {{{{clock}}}} = the time; \
         {{{{updated|ago}}}} turns a source timestamp (ISO or unix seconds) into 5 MIN AGO / 5 DK ÖNCE. render_ui rejects \
         a heading, label or value that is only the current time, weekday or date as text; an event's own time stays \
         text when the words say what it is (\"STANDUP 09:30\"), and List, Table and Timeline items are not checked.\n\
         Generative material: Pattern (halftone, hatch, dotfield, rings) for illustration, Glyph (your own dot-matrix \
         pictogram, rows of 0/1) for a mark, Shape (hairlines on the 12-column grid) for a diagram, Image with dither \
         for a printed photo (import_image first). Image tone:\"color\" only where colour is the content: album art, \
         a photo the user wants to see as it is.\n\
         {}",
        spec::catalog_text(),
        budgets.join(", "),
        spec::WORDS_MAX,
        controller_guide()
    )
}

/// Controller tiles: direct actions, fast local sources and the media recipe.
pub fn controller_guide() -> String {
    format!(
        "CONTROLLER TILES (the OS runs them; you are not involved after render_ui):\n\
         - Button run: an argv the OS runs on click, then it refreshes the tile's source at once. Never a shell \
         string, never {{{{bindings}}}} inside run. Allowed: {}.\n\
         - Fast sources: command and media sources may refresh every 1 s (urls stay at 30 s or more); the OS polls \
         them only while the tile is on screen.\n\
         - MEDIA RECIPE (\"make a Spotify tile\", \"a media player\"): source {{\"media\": true}}; add \"player\": \
         \"spotify\" and pass -p spotify to playerctl when the user names Spotify, leave both out for any player. It \
         yields status (playing|paused|stopped|none), playing, title, artist, album, art (cover URL), position and \
         length (s), progress (0-100), elapsed, total, time (\"1:24 / 3:20\"), player, state and toggle (localized \
         words). With no player, title is the localized \"Nothing playing\" and art is empty: that is the empty \
         state, nothing else to do. One call, in English:\n{}\n\
         The same in Turkish:\n{}",
        ACTION_RULES,
        media_example("en"),
        media_example("tr")
    )
}

/// What a Button `run` accepts, in one line (os-genui/src/action.rs is the source of truth).
pub const ACTION_RULES: &str = "playerctl [-p NAME] play|pause|play-pause|stop|next|previous|position V|volume V|\
shuffle On|Off|Toggle|loop None|Track|Playlist; wpctl set-volume|set-mute|set-default; pactl set-sink-volume|\
set-sink-mute|set-source-volume|set-source-mute|set-default-sink|set-default-source; brightnessctl [-d DEV] set V; \
notify-send [-u U] [-t MS] SUMMARY [BODY]; xdg-open https://URL; os-ctl prompt|settings|new|heartbeat|connect; \
hyprctl dispatch \"hl.dsp.focus({ workspace = N })\" or \"hl.dsp.focus({ window = \\\"class:NAME\\\" })\"; os-term, \
os-settings, os-agents (no arguments); os-files [FOLDER]. Anything else is rejected";

/// A complete now-playing tile (render_ui arguments) that follows Spotify, in `lang` ("en" or "tr").
pub fn media_example(lang: &str) -> Value {
    let tr = lang == "tr";
    let ctl = |cmd: &str| json!(["playerctl", "-p", "spotify", cmd]);
    json!({
        "id": "now-playing",
        "title": if tr { "Çalan" } else { "Now playing" },
        "size": "3x2",
        "material": "glass",
        "source": { "media": true, "player": "spotify" },
        "spec": { "type": "Stack", "props": { "direction": "horizontal", "gap": 16 }, "children": [
            { "type": "Image", "props": { "key": "art", "src": "{{art}}", "tone": "color", "fit": "cover" } },
            { "type": "Stack", "props": { "gap": 8 }, "children": [
                { "type": "Heading", "props": { "key": "title", "text": "{{title}}", "level": 2 } },
                { "type": "Text", "props": { "key": "artist", "text": "{{artist}}", "tone": "muted" } },
                { "type": "Progress", "props": { "key": "pos", "value": "{{progress}}", "style": "bar" } },
                { "type": "Text", "props": { "key": "time", "text": "{{time}}", "size": "sm", "tone": "muted" } },
                { "type": "Stack", "props": { "direction": "horizontal", "gap": 8 }, "children": [
                    { "type": "Button", "props": { "key": "prev", "label": if tr { "Önceki" } else { "Prev" }, "run": ctl("previous") } },
                    { "type": "Button", "props": { "key": "toggle", "label": "{{toggle}}", "run": ctl("play-pause") } },
                    { "type": "Button", "props": { "key": "next", "label": if tr { "Sonraki" } else { "Next" }, "run": ctl("next") } }
                ] }
            ] }
        ] }
    })
}

const DESKTOP_GUIDE: &str = "DESKTOP GUIDE
- The desktop is a 6-column bento grid read top to bottom; the user owns the order (arrange proposes a new one,
  the user keeps or reverts it).
- One hero tile: the most important fact today, often the only ceramic tile. Everything else is quieter.
- Vary the forms: no more than 3 tiles built from the same main component; mix numbers, a chart, a list, a visual.
- Spread red: at most one red element per tile, and only a few tiles with red at all.
- Keep rows balanced: a dense tile next to a light one.
- Group related tiles with arrange groups; remove one stale tile with remove_ui, many with retire.
- Chores in one call: for anything that touches more than one tile use select first, then retire, edit_many, \
  render_many, append_item or restore_batch. Never call remove_ui or render_ui in a loop.
- Before a desktop-wide change, desktop_snapshot exists; arrange takes one automatically.";

fn deck_guide() -> String {
    format!(
        "DECK GUIDE\n\
         Two phases. 1) create_deck phase:\"outline\" with title, lang, arc (one line per slide, each starting with hook, \
         tension, evidence, turn or close), signature (the one bold move the deck is remembered for, starting with its \
         move name, e.g. \"giant-number: 1 m drop\") and slides [{{title, move}}]. The OS shows a 2x2 outline tile and \
         offers BUILD, SHORTER, MORE DATA, CHANGE ANGLE. Wait for the user's choice. 2) create_deck phase:\"build\" with \
         the id and the full slides. The OS checks them and offers PRESENT, EXPORT PDF, EDIT TONE.\n\
         Moves: {}.\nLayouts: {}.\n\
         Slide: {{id, move, layout, title, spec (element tree), transition: morph|cut, build: bool, notes}}. Elements with \
         the same `key` on adjacent slides morph into each other.\n\
         Light: one stage light per deck (light: {}), set on the deck, never per slide.\n\
         Rules: no two adjacent slides with the same layout; at least one bold move (giant-number, full-bleed-dither, \
         chart-hero) per 4 slides; the first and last slides are not lists; at least 20% of slides carry a Display, Chart, \
         dithered Image, Pattern or Glyph; titles at most 8 words, statements at most 12, lists at most 5 items; a \
         deck over 8 slides has a number or image-full slide; the signature's move appears in a slide.\n\
         Every slide gets the system identity automatically: a mono kicker (03 / 12 · SECTION), capsule segments at the \
         bottom and at most one dot-matrix hero. The stage opens only when the user presses PRESENT (play_deck offers it).\n\
         EXAMPLE DECKS (the two create_deck calls of each; the numbers come from the user's data_file or carry est:true):\n{}",
        MOVES.join(", "),
        LAYOUTS.join(", "),
        LIGHTS.join("|"),
        example_decks().iter().map(Value::to_string).collect::<Vec<_>>().join("\n")
    )
}

/// Three short worked decks (en and tr), each as its outline and build calls. They pass the deck lint.
pub fn example_decks() -> Vec<Value> {
    vec![
        json!({
            "outline": {
                "phase": "outline", "id": "cloud-bill", "title": "Cloud bill Q4", "lang": "en", "audience": "engineering leads",
                "data_file": "~/Documents/cloud-costs.csv", "light": "key_left", "signature": "giant-number: 2× in one quarter",
                "arc": ["hook: the bill doubled in one quarter", "evidence: storage drove most of the growth",
                        "turn: three cuts bring it back", "close: one sprint pays for itself"],
                "slides": [{ "title": "The bill doubled", "move": "giant-number" }, { "title": "Storage drove the growth", "move": "chart-hero" },
                           { "title": "Three cuts", "move": "list" }, { "title": "One sprint pays for itself", "move": "pattern" }]
            },
            "build": { "phase": "build", "id": "cloud-bill", "slides": [
                { "id": "s1", "move": "giant-number", "layout": "number", "title": "The bill doubled", "notes": "Pause after the number.",
                  "spec": { "type": "Metric", "props": { "key": "bill", "label": "Q4 vs Q3", "value": "2×", "tone": "accent" } } },
                { "id": "s2", "move": "chart-hero", "layout": "chart", "title": "Storage drove the growth",
                  "spec": { "type": "Stack", "children": [
                    { "type": "Chart", "props": { "key": "bill", "kind": "bar", "data": [41, 44, 52, 61, 78, 90],
                      "labels": ["Jul", "Aug", "Sep", "Oct", "Nov", "Dec"], "highlight": 5, "unit": "k" } },
                    { "type": "Text", "props": { "text": "Storage is most of the rise.", "tone": "muted" } }] } },
                { "id": "s3", "move": "list", "layout": "list", "title": "Three cuts",
                  "spec": { "type": "List", "props": { "items": ["Expire old snapshots", "Move logs to cold storage", "Right-size the build fleet"] } } },
                { "id": "s4", "move": "pattern", "layout": "split", "title": "One sprint pays for itself", "transition": "cut",
                  "spec": { "type": "Stack", "children": [
                    { "type": "Text", "props": { "text": "Approve one sprint for the cuts." } },
                    { "type": "Pattern", "props": { "kind": "rings", "seed": 4, "focus": [0.5, 0.5], "reach": 0.9 } }] } }
            ] }
        }),
        json!({
            "outline": {
                "phase": "outline", "id": "onboarding", "title": "Ready on day one", "lang": "en", "light": "top",
                "signature": "giant-number: five days to get access",
                "arc": ["hook: new hires wait a week for access", "tension: every team does it by hand",
                        "turn: one request covers all of it", "close: ready to work on day one"],
                "slides": [{ "title": "Five days to get access", "move": "giant-number" }, { "title": "I lost my first week", "move": "quote-ceramic" },
                           { "title": "One request, three steps", "move": "timeline" }, { "title": "Ready on day one", "move": "glyph" }]
            },
            "build": { "phase": "build", "id": "onboarding", "slides": [
                { "id": "s1", "move": "giant-number", "layout": "number", "title": "Five days to get access",
                  "spec": { "type": "Display", "props": { "key": "days", "label": "Days to access", "value": "5", "est": true } } },
                { "id": "s2", "move": "quote-ceramic", "layout": "quote", "title": "I lost my first week",
                  "spec": { "type": "Quote", "props": { "text": "I lost my whole first week to tickets.", "by": "A new engineer" } } },
                { "id": "s3", "move": "timeline", "layout": "split", "title": "One request, three steps",
                  "spec": { "type": "Stack", "children": [
                    { "type": "Timeline", "props": { "now": 2, "items": [
                      { "at": "Day 1", "text": "One request" }, { "at": "Day 1", "text": "Accounts ready" }, { "at": "Day 2", "text": "First change in" }] } },
                    { "type": "Shape", "props": { "rows": 6, "items": [
                      { "line": [1, 3, 11, 3] }, { "ring": [2, 3, 1] }, { "ring": [6, 3, 1] }, { "ring": [10, 3, 1], "weight": 2 }] } }] } },
                { "id": "s4", "move": "glyph", "layout": "statement", "title": "Ready on day one",
                  "spec": { "type": "Glyph", "props": { "key": "mark", "bitmap": [
                    "000000001", "000000011", "000000110", "100001100", "110011000", "011110000", "001100000"] } } }
            ] }
        }),
        json!({
            "outline": {
                "phase": "outline", "id": "haftalik-ozet", "title": "Haftalık özet", "lang": "tr", "light": "center",
                "signature": "giant-number: satış yüzde 18 arttı",
                "arc": ["hook: bu hafta satış rekor kırdı", "evidence: artış yeni müşterilerden geldi",
                        "turn: iade oranı da yükseldi", "close: gelecek hafta iadelere odaklanıyoruz"],
                "slides": [{ "title": "Satış rekor kırdı", "move": "giant-number" }, { "title": "Artış yeni müşterilerden", "move": "split-hatch" },
                           { "title": "İadeler de arttı", "move": "giant-number" }, { "title": "Gelecek hafta her iadeyi bir gün içinde arıyoruz", "move": "quote-ceramic" }]
            },
            "build": { "phase": "build", "id": "haftalik-ozet", "slides": [
                { "id": "s1", "move": "giant-number", "layout": "number", "title": "Satış rekor kırdı",
                  "spec": { "type": "Metric", "props": { "key": "satis", "label": "Haftalık satış", "value": "+18", "unit": "%", "est": true, "tone": "accent" } } },
                { "id": "s2", "move": "split-hatch", "layout": "split", "title": "Artış yeni müşterilerden",
                  "spec": { "type": "Stack", "children": [
                    { "type": "Text", "props": { "text": "Artışın çoğu bu hafta gelen yeni müşterilerden." } },
                    { "type": "Pattern", "props": { "kind": "hatch", "density": 0.6, "focus": [0.7, 0.3], "reach": 0.7 } }] } },
                { "id": "s3", "move": "giant-number", "layout": "number", "title": "İadeler de arttı",
                  "spec": { "type": "Metric", "props": { "key": "iade", "label": "İade oranı", "value": "4.1", "unit": "%", "est": true } } },
                { "id": "s4", "move": "quote-ceramic", "layout": "statement", "title": "Gelecek hafta her iadeyi bir gün içinde arıyoruz",
                  "spec": { "type": "Text", "props": { "text": "Sorumlu: destek ekibi", "tone": "muted" } } }
            ] }
        }),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spec::{lint_tile, Report, TileContext};

    /// The media recipe the agent copies must pass validation and the tile lint in both languages.
    #[test]
    fn media_example_is_valid() {
        for lang in ["en", "tr"] {
            let ex = media_example(lang);
            let r = Report::check(&ex["spec"], "spec");
            assert!(r.errors.is_empty(), "{lang}: {:?}", r.errors);
            let cx = TileContext { title: ex["title"].as_str().unwrap(), size: "3x2", material: Some("glass"), source_every: Some(1), data_file: false };
            let lints = lint_tile(&r, &cx);
            assert!(lints.iter().all(|l| l.starts_with("LANG")), "{lang}: {lints:?}");
        }
        assert!(controller_guide().contains("\"media\": true"));
    }
}

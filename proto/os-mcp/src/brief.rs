//! DESIGN_BRIEF (prepended to render_ui and create_deck) and get_design_guide.
//! The deck topic's worked example decks (en and tr) are added with os-proof (package W22).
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
9 Give elements stable `key`s. Prefer live `source` over hardcoded values.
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
         Generative material: Pattern (halftone, hatch, dotfield, rings) for illustration, Glyph (your own dot-matrix \
         pictogram, rows of 0/1) for a mark, Shape (hairlines on the 12-column grid) for a diagram, Image with dither \
         for a printed photo (import_image first).",
        spec::catalog_text(),
        budgets.join(", "),
        spec::WORDS_MAX
    )
}

const DESKTOP_GUIDE: &str = "DESKTOP GUIDE
- The desktop is a 6-column bento grid read top to bottom; the user owns the order (arrange proposes a new one,
  the user keeps or reverts it).
- One hero tile: the most important fact today, often the only ceramic tile. Everything else is quieter.
- Vary the forms: no more than 3 tiles built from the same main component; mix numbers, a chart, a list, a visual.
- Spread red: at most one red element per tile, and only a few tiles with red at all.
- Keep rows balanced: a dense tile next to a light one.
- Group related tiles with arrange groups; remove what is stale (remove_ui sends it to the attic).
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
         bottom and at most one dot-matrix hero. The stage opens only when the user presses PRESENT (play_deck offers it).",
        MOVES.join(", "),
        LAYOUTS.join(", "),
        LIGHTS.join("|")
    )
}

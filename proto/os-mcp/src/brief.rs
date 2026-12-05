//! DESIGN_BRIEF (prepended to render_ui and create_deck) and get_design_guide.
//! The deck topic ends with three worked example decks (en and tr) as JSON.
use crate::deck::{LAYOUTS, LIGHTS, MOVES};
use crate::registry::{arg, object, ok, Outcome, Tool};
use crate::spec;
use crate::tiles::SIZES;
use serde_json::{json, Value};

pub const DESIGN_BRIEF: &str = "\
DESIGN BRIEF: an instrument in a room with light (Teenage Engineering x Nothing). Make it beautiful unless told otherwise.
1 Tiles: a catalog widget first (tile_catalog, tile_kit {entry}: instant, local), its spec adapted (tile_spec), a kit,
  a spec last (MAKE in render_ui); tile_patch changes one.
  Tiles are a layer under the windows (no tile column or region). A tile is as big as its content: two lines are a
  2x1, never a 2x2; without a size the OS picks it, and an empty or overflowing tile is shrunk, refused or linted SIZE.
  FOUR SIZES: every tile ships four layouts, S 1x1, M 2x1, L 2x2 and XL 4x2: `spec` is the one at `size`, `views`
  the other three ({\"1x1\": ..., \"2x1\": ..., \"4x2\": ...}), same source and state. Each larger one shows MORE
  (rows, a chart, a list, a matrix), never the same tile scaled. CI: S the result and branch; M adds the last 12
  runs as cells; L adds the failing test and a Rerun key; XL a branch x run matrix with durations. Weather: S 14°
  and its word; M adds a 6-hour bar strip; L a 12-hour curve and rain chance; XL 24 h and seven days. Media: S a
  progress ring; M title, artist, play and next; L adds the cover and a scrubber; XL album, time and every key.
  Missing layouts are linted VIEWS; S and M are derived from your hero when you give none.
  Keys are icon-first: a Button, Keypad key or chip with an `icon` shows the icon alone (its label is the tooltip);
  text only where an icon would be ambiguous.
2 Compose: one hero, large (Display, Metric, Ring), from real data; supporting facts in a structured grid (KeyValue
  rows, a Metric row); a visual when the data allows (Chart, Sparkline, Ring, Calendar). Align left edges, one gap
  size. A 1x1 or 2x1 tile needs no hero: never add a Pattern, Glyph or a Display of the title to have one.
3 Numbers are heroes or rows, never inside sentences: \"Humidity 75%\" is a KeyValue row.
4 NEVER invent numbers: every value comes from a `source`, a file the user named, or est:true.
5 Ink is neutral; one key datum per tile/slide: tone accent (orange) or warn/bad (red). Icons come from the OS line
  set (Icon, icon props): never pictures of icons, never emoji.
6 Type: at most 3 styles per tile (hero, body, muted). Labels are short nouns.
7 Banned: separators \"·\" \"—\" \"//\" \"|\", numbering ornaments (\"01\", \"02/04\"), exclamation marks, filler, the
  current time or date typed as text ({{clock|time}}, {{clock|date}} are live).
8 Every tile shares one panel colour: never ask for a coloured or pastel tile. A cell turns red only by state
  (its hero has tone bad, its source fails). Ceramic marks today's most important fact (it ranks first, no fill);
  `plate` tags one or two tiles per scene with a hue chip in the header. Prefer a live `source`; stable keys.
9 A tile is an answer or a small app: the user acts in place (Checklist, Toggle, Slider, Segmented, Input). Next
  steps: `actions`, one row of 1-3 verb chips (Reply, Snooze, Summarize); tile-specific extras go in `menu`.
10 Write in the language the last result names (LANG). Motion is opt-in: marquee:true (Text, Heading, List,
  NowPlaying) scrolls a long line; List rotate:6 shows one item at a time; typewriter:true types a short text once;
  pulse:true lights a changed value. At most two marquee/rotate per tile, none in a 1x1.";

/// Tiles that run by themselves and from the keyboard (render_ui's description).
pub const PLATFORM: &str = "RUNNING TILES (games, simulations, live instruments; local, no model). They run only while the user has the tile
open or focused (a click on it; Escape or a click elsewhere lets go), never in the background:
- every: {\"ms\": 150, \"do\": [set|toggle|append|remove|clear ops], \"while\": \"=!state.over\"}, at most 15 ticks/s.
- keys: {\"left\": ops, \"space\": true} or [\"left\", \"right\"] (true or a list: to logic). up down left right space
  enter backspace tab a-z 0-9; never Escape or Ctrl/Alt/Super keys (they stay the OS's).
- logic: Luau source defining function tick(s, dt) and/or key(s, k) that return the new state table (nil keeps it).
  Sandbox: math string table bit32 utf8 only (no io, os, require, load), read-only globals, 8 ms and 200k steps a
  call, 4 MB, 16 KB of source, math.random seeded per call. Lists are 1-based tables and come back as JSON arrays.
  It is run once (tick, then each bound key) when rendered; at run time an error stops the tile and shows why.
- Cells: a dot grid {cols, rows, points: [[x, y]] or {x, y, tone}, cells: [\"#.o\"], tone ink|muted|faint|action,
  layers: [{points, tone}]}, max 64 a side and 2048 cells: boards, life grids, year dots.
  tap: \"cell\" with do: {\"key\": \"tap\"}: a click on a dot writes [x, y] to state.cell, then runs do.
  toss: coin|dice with face (a letter; 1-6 or a list), at (=now when tossed), word: a coin that spins or dice
  that roll, in dots.
- expressions also: [a, b] lists, if(c, a, b), mod(a, b), includes(x, v), keys(o), values(o), random(),
  random(n), random(a, b), map(list, x => expr), filter(list, x => expr).
- source {\"watch\": \"~/notes/todo.md\"} or a folder (read again the moment it changes; a folder is {entries:
  [{name, dir, size, modified}], count, files, folders}), or a read-only argv [\"df\", \"-h\", \"/\"] (df free date
  uptime uname, playerctl status|metadata, wpctl get-volume, pactl get-*, brightnessctl get|info) every >= 2 s.
Kits snake and life are ready-made games on Cells.
WINDOWS: a window a tile opens (launch, open) floats centred on the workspace on screen; if it opens on another
workspace, the OS switches there.";

/// How a tile is made, fastest first (render_ui): catalog widgets as they are or adapted, kits, patches,
/// recall, then the recipes no kit covers.
pub fn make_order() -> String {
    format!(
        "MAKE, fastest first: tile_catalog finds the closest designed widget; tile_kit {{entry}} adds it as is or \
         with params; tile_spec {{entry, size}} gives its render_ui args to copy, changing only what differs; \
         tile_kit {{kit}}; tile_patch to change a tile (never render it again); tile_recall for one made before; \
         recipe + fields (+ source) for:\n{}",
        crate::recipes::catalog_text_of(&["calendar", "agenda", "ticker", "quote", "note", "contact"])
    )
}

/// How a set of tiles is built (render_ui and render_many only).
pub const DASHBOARD: &str = "\
DASHBOARD (several tiles, \"make me a dashboard\"): ONE render_many call with every tile is the whole job; its result is
the review (FIXED, LINT, source check, desktop map). Then reply in one line. No list_ui, preview, get_design_guide or
curl before or after: [OS context] lists the desktop and render probes each source.
- Tiles may be catalog entries {entry, params?, id} or kit calls {kit, params, id}. One per interest the user
  names, with live data or something to do.
  Software: kit feed {url: https://hn.algolia.com/api/v1/search?tags=front_page&hitsPerPage=8, items: hits, key:
  title}. Memes: an Image of https://meme-api.com/gimme/ProgrammerHumor ({{url}}, caption {{title}}). A hobby
  (synths): kit feed of https://meme-api.com/gimme/<subreddit>/5 (items memes, key title). Music: kit nowplaying
  only when a player runs. Tools: kits. Never one tile that merely lists the interests.
- Minimal, small, \"az yer\": 1x1 and 2x1 (2x2 for one picture); 3x2 or larger only when asked. 4 to 6 tiles.
- An empty state is never a hero: no player, no data, no tile.";

pub const TOOLS: &[Tool] = &[Tool {
    name: "get_design_guide",
    describe: || {
        "The full design guide behind the DESIGN BRIEF: topic tile (components, density budgets, materials, red), \
         desktop (how tiles work together) or deck (the two-phase deck flow, moves, layouts, the narrative arc). \
         The render_ui description is complete for tiles and dashboards: topic tile answers with a pointer unless \
         full:true (a component you cannot place from the catalog). Use this for decks or a whole-desktop redesign."
            .into()
    },
    schema: || {
        object(
            json!({
                "topic": { "type": "string", "enum": ["tile", "desktop", "deck"] },
                "full": { "type": "boolean", "description": "topic tile: the whole guide (long)" }
            }),
            &["topic"],
        )
    },
    run: guide,
}];

fn guide(args: &Value) -> Outcome {
    match arg(args, "topic") {
        "tile" if args.get("full").and_then(Value::as_bool) != Some(true) => ok(
            "The render_ui description is the tile guide (brief, recipes, components, sources). A dashboard is one \
             render_many call; its result is the review. Pass full:true only for a component the catalog does not explain.",
        ),
        "tile" => ok(tile_guide().replace("{ICONS}", &spec::icon_names().join(", "))),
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
         Density budget (a List/KeyValue/Steps/Timeline item or Table row is a line, a Chart, Calendar, Image, Pattern, \
         Glyph or Shape 3, Display/Gauge 2, anything else 1): {}.\n\
         Words: at most {} per tile. Labels at most 18 characters, Metric/Display values at most 10.\n\
         Red (one per tile): tone accent|warn|bad, a Gauge or Progress past warn, a Chart highlight, a Timeline now, or \
         one Shape item with accent:true. A second red element is drawn as plain ink.\n\
         Materials: glass by default for numbers; solid is chosen automatically for prose; ceramic marks \
         today's single most important fact (layout rank, not a fill; every tile is one panel colour) (at most one per six tiles, never on a fast source).\n\
         Numbers: every Metric, Display, Gauge or Chart value comes from a source, a data_file the user named, or carries \
         est:true (drawn with a ~). Hero numbers are big tabular figures; only a Countdown or Timer reads in dot-matrix.\n\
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
         {}\n{}\n{}\n{}",
        spec::catalog_text(),
        budgets.join(", "),
        spec::WORDS_MAX,
        COMPONENT_GUIDE,
        golden_text(),
        four_sizes_text(),
        controller_guide()
    )
}

/// When to reach for which component (tile topic).
pub const COMPONENT_GUIDE: &str = "WHICH COMPONENT
- A number with its change: Delta (value + previous) rather than Metric + text. A trend beside a number or in a \
row: Sparkline. A share of a whole or a fill level: Ring (segments for parts, value + warn for a level). \
Activity over days: Heatmap (rows 7, one cell per day; a year wants 3x2). Several numbers side by side: Metrics \
in a horizontal Stack or Grid (there is no separate stat row).
- Time: Countdown to a moment (live, no source needed for a fixed date), Agenda for today's schedule (it marks \
what is on and draws the current-time line), Calendar for a month with marked days, Timeline for a story of \
steps.
- People and links: Avatar (initials unless you have a picture), LinkCard (a press opens it; https only), Rating.
- Media: NowPlaying is the compact player card for a media source (bind title, artist, art, progress, time, \
playing; set player when you pass -p to playerctl).
- Interactive (each needs its own key): Checklist (at most 12 items), Toggle, Slider, Stepper (a number with - and + \
keys: a count, minutes, an amount), Segmented (2 to 5 \
options), Input. The user's value is kept in the tile's state.json, bound as {{state.<key>}} and shown by \
list_ui. on_change state (default) keeps it quietly; on_change agent also sends you one line (Tile 'groceries': \
the user checked 'Milk' in Groceries.): use it only when you must act on the change. Re-rendering keeps the \
user's values; pass render_ui state to change them.
- Text the user writes (a note, a journal): one Input with multiline, markdown, page and autosave true fills \
the tile, shows Markdown and is edited in place; name its key in user_text. Prefer tile_kit notes. Text or \
Markdown with markdown:true renders # headings, lists, - [ ] tasks, `code` and links.
- Next steps: render_ui `actions`, one row of 1-3 chips at the tile's foot, each {label, icon?} and one of prompt \
(runs through you with the tile referenced), url, file, copy, refresh:true or run (an allowed command). Labels are \
verbs (Reply, Snooze, Summarize): the obvious next moves, not a menu of everything. More tile-specific steps go in \
`menu` (at most 6, right click). Destructive steps are prompts with danger:true and confirm (asked first).
- Icons: Icon, or the icon prop of Badge, Button, Metric, Delta, List and Actions chips. Names: {ICONS}.
- Skeleton: placeholder shapes (text, metric, chart, list) for a tile you are about to fill.";

/// What beautiful means here: three hand-made tiles (for when no recipe fits), each filling its size with
/// one hero, a structured grid of facts and a visual. They pass render_ui's taste checks unchanged.
pub fn golden() -> Vec<(&'static str, Value)> {
    vec![
        ("3x1", json!({ "type": "Grid", "props": { "columns": 12, "gap": 16 }, "children": [
            { "type": "Metric", "props": { "span": 4, "key": "cpu", "label": "CPU", "icon": "cpu", "value": "{{cpu|round}}", "unit": "%" } },
            { "type": "Metric", "props": { "span": 4, "key": "mem", "label": "Memory", "icon": "memory-stick", "value": "{{mem|round}}", "unit": "%" } },
            { "type": "Sparkline", "props": { "span": 4, "key": "load", "label": "Load", "data": "{{load|tail:30}}" } }] })),
        ("2x2", json!({ "type": "Stack", "props": { "gap": 16 }, "children": [
            { "type": "Grid", "props": { "columns": 12, "gap": 16 }, "children": [
                { "type": "Metric", "props": { "span": 5, "key": "unread", "label": "Unread", "icon": "mail", "value": "{{unread}}" } },
                { "type": "KeyValue", "props": { "span": 7, "key": "latest", "items": [
                    { "key": "From", "value": "{{latest.from}}" }, { "key": "Received", "value": "{{latest.date|ago}}" }] } }] },
            { "type": "List", "props": { "key": "subjects", "items": "{{subjects|take:6}}" } }] })),
        ("3x2", json!({ "type": "Stack", "props": { "gap": 16 }, "children": [
            { "type": "Grid", "props": { "columns": 12, "gap": 16 }, "children": [
                { "type": "Metric", "props": { "span": 4, "key": "passed", "label": "Tests passed", "icon": "check", "value": "{{passed|round}}" } },
                { "type": "KeyValue", "props": { "span": 8, "key": "build", "items": [
                    { "key": "Branch", "value": "{{branch}}" }, { "key": "Commit", "value": "{{sha}}" }, { "key": "Took", "value": "{{seconds|round}} s" }] } }] },
            { "type": "Chart", "props": { "key": "times", "kind": "bar", "data": "{{durations|tail:20}}", "label": "Build time", "unit": "s" } }] })),
    ]
}

fn golden_text() -> String {
    let tiles: Vec<String> = golden().into_iter().map(|(size, spec)| format!("{size}: {spec}")).collect();
    format!(
        "WHAT BEAUTIFUL MEANS (when no recipe fits): one hero; facts in a 12-column Grid or KeyValue rows; a visual \
         from the same data; one gap (16) everywhere; the tile filled. render_ui fixes slop typography and numbers \
         chained in a sentence, moves a half-empty tile to the size that fits, and refuses pictures used as icons, \
         numbers buried in prose and empty tiles.\n{}",
        tiles.join("\n")
    )
}

/// The four-size worked examples (sizes.rs) as the tile guide prints them.
pub fn four_sizes_text() -> String {
    format!(
        "FOUR SIZES, worked (render_ui arguments; L is spec, S M XL are views; each larger layout shows more):\n{}",
        crate::sizes::examples_text()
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
         - MEDIA (\"make a Spotify tile\", \"a media player\"): render_ui recipe:\"media\" (field player) does it all. \
         By hand: source {{\"media\": true}}; add \"player\": \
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
- The desktop is a 6-column bento grid; every tile has its own cell on each workspace and the user moves
  tiles freely (holes are theirs to keep). New tiles take the first free hole; give render_ui a cell only when
  the user names a place. arrange proposes a new order, which the user keeps or reverts.
- One hero tile: the most important fact today, often the only ceramic tile. Everything else is quieter.
- One panel colour for every tile: never coloured or pastel tiles. A tile's cell goes red only when it fails (its
  hero has tone bad, or its source breaks); `plate` is only the hue chip in a tile's header.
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
         Every slide gets the system identity automatically: a mono kicker (the deck title), capsule segments at the \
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

    /// The golden tiles in the guide pass validation and every taste check at their size.
    #[test]
    fn golden_tiles_are_clean() {
        for (size, spec) in golden() {
            let r = Report::check(&spec, "spec");
            assert!(r.errors.is_empty(), "{size}: {:?}", r.errors);
            let mut fixed = Vec::new();
            let mut repaired = spec.clone();
            crate::taste::repair(&mut repaired, "spec", &mut fixed);
            assert!(fixed.is_empty() && repaired == spec, "{size}: {fixed:?}");
            let v = crate::taste::judge(&spec, "spec", size, true);
            assert!(v.errors.is_empty() && v.lints.is_empty() && v.size == size, "{size}: {v:?}");
        }
    }

    /// The brief asks for all four layouts with the spec's three examples; the guide carries them worked.
    #[test]
    fn the_brief_asks_for_four_sizes() {
        for needle in ["FOUR SIZES", "S 1x1, M 2x1, L 2x2 and XL 4x2", "never the same tile scaled", "CI:", "Weather:", "Media:"] {
            assert!(DESIGN_BRIEF.contains(needle), "{needle}");
        }
        let guide = tile_guide();
        assert!(guide.contains("FOUR SIZES, worked") && guide.contains("\"id\":\"ci\"") && guide.contains("\"id\":\"now-playing\""), "worked examples");
        let schema = crate::tiles::schema_render_ui();
        let views = schema["properties"]["views"]["description"].as_str().unwrap();
        assert!(views.contains("1x1") && views.contains("2x1") && views.contains("4x2") && views.contains("always"), "{views}");
    }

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

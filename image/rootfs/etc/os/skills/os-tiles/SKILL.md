---
name: os-tiles
description: Builds desktop tiles on this OS fast and well (live data cards, small apps, dashboards, boards, lists, timers, calendars). Use when the user asks to show, track, monitor, count, plan or control something on the desktop, asks for a widget, tile, dashboard, board, counter, timer, list, tracker or calendar, or wants an existing tile changed, fixed, resized or made prettier; also when writing, checking or testing a tile spec with render_ui, render_many, tile_catalog, tile_kit, tile_spec, tile_patch, tile_act or arrange.
---

# Tile builder

A tile is an answer or a small app on the desktop, drawn by the OS in the Paper Instrument look.
Tiles are a layer under the windows: glanceable, quiet at rest, never a document.

## The owner's rules

1. Tiles are a layer under the windows: never reserve room for them beside a window.
2. A window a tile opens floats centred on the current workspace, or the shell switches to the
   workspace it belongs to (the shell does this itself; do not script it).
3. Buttons are icon-first: an `icon` on every key and chip; the label becomes the tooltip.
4. The size fits the content: two lines are a 1x1 or 2x1, never a big tile (the checks enforce it).
5. Responsive tiles: ship four layouts, S 1x1, M 2x1, L 2x2, XL 4x2: `spec` is the layout at
   `size`, `views` {size: spec} holds the others (one shared state, source and logic). Each larger
   one shows more (rows, a chart, a list), never the same tile scaled; a missing or equal layout is
   linted `VIEWS`. A size without its own view uses the nearest smaller one.
6. Catalog widgets first (tile_catalog, tile_kit {entry}, tile_spec), a spec from scratch last.
7. Free bento placement: every tile has its own cell per workspace and the user moves tiles freely
   (holes stay). New tiles take the first free hole; pass render_ui `cell: [col, row]` only when the
   user names a place. `arrange` only when the user asks for another order or size.
8. Media in tiles: still images work (Image, `import_image`); animations, video and 3D do not.
9. No outside product names in anything a tile shows or a commit says.

## Fastest first

1. **A catalog widget as is** (`tile_catalog {query, category?, size?}` -> `tile_kit {entry}`): 83
   designed, checked widgets (what the user sees in New tile). Search in English or Turkish.
2. **A catalog widget with params** (`tile_kit {entry, params, size?, cell?, plate?}`): the given
   params, size and plate override the entry's own.
3. **A catalog widget adapted** (`tile_spec {entry, size}`): its render_ui args with views for its
   other sizes. Copy them into render_ui (or render_many) and change only what differs (title, a
   label, a key, the source). To change a tile already on the desktop, `tile_patch {id, ops}`
   instead (JSON Patch on `/title`, `/size`, `/spec/...`, `/plate`, `/source/every`, `/actions/-`,
   a kit's `/params/<name>`; `from:<id>` copies a tile first). Never render a tile again to change
   one thing.
4. **A kit** (`tile_kit {kit, params}`): checklist, tasks, counter, timer, expenses, habits, notes,
   countdown, weather, stat, links, kanban, reading, calculator, converter, worldclock, nowplaying,
   sysmon, feed, clock, snake, life, plus the catalog widgets' own kits (today, month, progress,
   moon, ring, tick, picture, photos, the gh* GitHub reads, notes*...). Data kits (expenses,
   habits, kanban, reading) take `collection:<name>` to share records. `tile_recall {query}`
   offers a tile made before.
5. **A recipe** (`render_ui {recipe, fields, source?}`): calendar, agenda, ticker, quote, note,
   contact.
6. **A spec from scratch** (`render_ui {id, title, size, spec, views, source?, actions?}`), last.
   Several tiles or a dashboard: one `render_many` call (up to 8; entry and kit calls allowed); its
   result is the review.
7. **Acting on a tile that exists** (`tile_act {id, action, args}`): add, tick or remove an item,
   set a note, count one more, as the tile's own keys would. The desktop context lists each tile's
   actions. A tile you build that holds a list should declare `acts` so you can do this later.

The descriptions of render_ui, tile_kit and tile_catalog are the authority: they are generated from
the code and list every component, prop, kit and limit of the running system.

## What makes a good tile

A tile earns its cell when the user gets the answer at a glance or does the small job in place.
The body box inside the frame is 168x76 px at 1x1, 390x76 at 2x1, 390x258 at 2x2, 612x258 at 3x2.

- **1x1: one figure.** A Metric or Display with a label, nothing else. A key only if the figure is
  the key (a count with a plus).
- **2x1: a strip of two facts**, or one fact and its key. 76 px of height holds two list rows
  (22 px each with 8 between), never three: the third row clips. Say two things, not three.
- **2x2: a small app.** An add field, the list with its ticks, a tally and one foot key; or a
  figure with its chart. Rows, not a bigger font.
- **3x2 and 4x2: a dashboard.** Columns side by side (a board), a month beside its agenda, a
  figure with a chart and a table. Only when the content needs it or the user asks.
- **A designed view per size.** Each size is its own layout that shows more, not the smaller one
  stretched.
- **No clipping, no wasted space.** Content fills 60% of the body or more. Numbers are sized to the
  tile (a lone Metric or Display takes the body's height; do not add a head line over a 1x1 figure). A half-empty tile means a smaller size or more rows.
- **States.** Empty (a line saying what is missing, with one key to fix it), loading (a Skeleton or
  an empty line, never a made-up zero) and error (what failed, with one key: retry, open settings,
  sign in; a failing source already tints the tile and says why). An empty state is never a hero.
- **Act in place.** A list the user can only read is a miss: tick, add, delete, move up, move to the
  next column, count, start, pause. Reading, adding and ticking happen on the tile (Records with
  `check`, a Form, a Stepper, a Timer), without the agent.
- **Icon-first keys.** An icon on every Button, Keypad key and chip; plus, play, pause, flag, trash,
  arrow-up. A text label only where no icon is clear; at most a verb.
- **One accent, one red.** Ink is neutral; a single tone (accent, warn, bad), highlight or `now`
  per tile marks the one thing that matters.
- **No border inside a border.** A key sits on the tile, not in an outlined chip or a Badge; a
  Record row is plain text, a tick and its row keys.
- **No decoration.** No badge or tag that carries no fact, no strip, glyph or pattern to fill space,
  no ornament, no separators.
- **Sentence case, short nouns.** Labels at most 18 characters, values at most 10, at most 40
  words, "Water, 3 d" rather than "WATER · 3 D".
- **The user's words.** Write in the language the last render result names (LANG).

## Rules the checks enforce

- **Size fits content.** Default 2x1. Sizes: 1x1, 2x1, 3x1, 2x2, 1x2, 3x2, 4x2, 6x1 and the tall
  2x3, 3x3, 4x3 (designed tiles stay within 1x1 to 4x2). Prefer 1x1 and 2x1 for the tile's own
  size, with the other layouts in `views`. A tile filled under 60% moves to the smaller size its
  content fits (`FIXED: size ...`), under 40% it is refused. Density budget (lines): 1x1 2, 2x1/1x2
  4, 3x1 7, 2x2 8, 6x1 10, 3x2 12, 4x2 and above 14. A List, KeyValue, Steps or Timeline item and a
  Table row is a line; a Chart, Calendar, Image, Pattern, Glyph, Shape 3; Display and Gauge 2.
- **Icon-first.** Give Metric, Delta, List, Badge, Button and action chips an `icon` from the OS
  line set (Lucide names; `get_design_guide {topic: "tile", full: true}` lists them). Never emoji,
  never a picture used as an icon.
- **One hero, real numbers.** At most one large element (Display, Metric, Ring, Gauge); a 1x1 or 2x1
  needs none. Every number comes from a `source`, a file the user named (`data_file`) or carries
  `est: true`. Numbers are heroes or KeyValue rows, never inside sentences.
- **Ink is neutral, one red.** Colour only from `tone` (accent, warn, bad), a Gauge/Ring/Progress
  past `warn`, a Chart or Heatmap `highlight`, a Timeline `now`, a Shape accent or a Cells grid's
  action cells, at most one per tile (a second is drawn as ink). `plate` gives a tile its own hue
  chip, at most 2 per scene. Never colour props.
- **No slop.** No `·` `—` `//` `|` separators, no "01" ornaments, no exclamation marks, at most 3
  text styles, never the current time or date typed as text: bind `{{clock|time}}`,
  `{{clock|day}}`, `{{clock|date}}`.
- **Calm.** Motion is opt-in (`marquee`, `rotate`, `typewriter`, `pulse`; at most two continuous per
  tile, none in a 1x1). A live source refreshes only while the tile is on screen; pick the slowest
  `every` that is still useful.
- **No duplicates.** A tile showing what a listed tile shows is refused: update that tile instead.
  Tiles with ids starting `ws-` belong to a workspace.

Components, options, sources, bindings, operations and expressions: [reference/spec.md](reference/spec.md).
Live data in one page of examples is in its "Live data" section. What the platform can and cannot do
(state machines, Cells, Luau logic, lean machines): [reference/platform.md](reference/platform.md).

## Common mistakes

Each is a fault the tile reviews found in real tiles.

1. **A third row at 2x1** (clipped, "Eggs" cut in half).
   Wrong: 2x1 with a KeyValue of three rows.
   Right: two facts at 2x1 (`items` of two, or two Metrics in a Grid), the rest in the 2x2 view.
2. **A read-only list.**
   Wrong: `{"type":"List","props":{"items":"{{tasks}}"}}` for a to-do.
   Right: a Form with one Input to add, and `{"type":"Records","props":{"key":"items","fields":["text"],"check":"done","delete":true,"reorder":true}}`
   to tick, delete and move up. At 2x1: Records with `where:{"done":false}`, `limit:2`, `check`.
3. **A text key.**
   Wrong: `{"type":"Button","props":{"label":"Add","do":{...}}}`.
   Right: `{"type":"Button","props":{"icon":"plus","label":"Add","do":{...}}}`. For one add field, a
   Form whose only child is an unlabelled Input draws the save key inside the field.
4. **Border in border.**
   Wrong: a Badge "Water 0" beside an outlined Button holding a tiny square.
   Right: a tick key at the row start and the row text "Water, 3 d" (Records `check`, or a
   Button `align:"start"` with an icon beside a Text).
5. **A flat board.**
   Wrong: one list with the status as a trailing word, or three outlined "To do 0" badges.
   Right: a Form with `values:{"status":"To do"}`, then per column a Records with `label`
   (name and count), `where:{"status":"Doing"}` and `move:{"field":"status","to":["To do","Doing","Done"]}`.
6. **An empty state in the corner.**
   Wrong: a glyph and a wide pencil key glued top left, or a blank slab.
   Right: `Image` with `empty:"Pick a picture"` and `edit:"file"` (one icon key beside the line),
   Records `empty:"Nothing here yet"`, List `empty`, Agenda `empty`.
7. **Text keys and zeros on a timer.**
   Wrong: a "Start" pill, a giant "0 Runs today".
   Right: `{"type":"Timer","props":{"key":"w","mode":"stopwatch","laps":true}}` (icon keys, numerals
   sized to the tile, laps listed under the keys on a tall tile). A countdown's finished runs:
   `log: "runs"` with `on_done: [{"append": "runs", "value": "=now"}]` marks today's under the keys.
8. **A number in a sentence.**
   Wrong: `"text": "Humidity 75% and wind 12 km/h"` (refused).
   Right: KeyValue `items:[{"key":"Humidity","value":"{{humidity}}%"},{"key":"Wind","value":"{{wind}}"}]`.
9. **A typed clock.**
   Wrong: `"text": "14:32"`.
   Right: `"text": "{{clock|time}}"`.
10. **The same layout at every size.** Wrong: `views` copies of one spec. Right: 1x1 the figure,
    2x1 the figure and one fact, 2x2 adds the chart or list, 4x2 a table or second column.
11. **Two reds.** Wrong: tone `bad` on two Metrics and a Chart `highlight`. Right: only the one that
    needs attention; the others stay ink.
12. **A button that does two things.** A Button has exactly one of `prompt`, `run`, `do`, `edit`.
    Use a list in `do` for several operations.

## Testing a tile

In a turn, the render result is the review: read its `FIXED`, `LINT`, `SOURCE OK` / `SOURCE FAILED` /
`UNBOUND` lines, fix with `tile_patch` and render nothing twice. Do not preview or screenshot tiles.
A refusal names the element and says what to change. What the lines mean:

- `FIXED: size 2x2 -> 2x1 ...` the content filled less than 60%: accept the smaller size, or add
  the missing rows. `FILL n%`: a big tile with an empty block; add a Chart or rows, or shrink it.
- `TRUNCATED path: about N characters fit`, or a row needs more px than the tile has: shorten the
  text, drop a row, or give the element `marquee`. Check every size's view, not only `size`.
- `DENSITY n lines (max m for size)`: remove rows, or move them to the larger view.
- `VIEWS missing ...` / `VIEWS 2x2 shows no more than 2x1`: add the layouts, each with more in it.
- `ACCENTS n (max 1)`, `HEROES n`, `STYLES n`, `MOTION`: keep one red, one hero, three text styles,
  two continuous animations.
- `UNSOURCED NUMBER`: add a `source`, `data_file`, or `est: true`.
- `UNKNOWN PROP path (ignored)`: the prop is not in the catalog; check the spelling against the
  render_ui description. `UNKNOWN ICON`: use a name from the OS set.
- `RECORDS ...: nothing in the tile adds to "key"`: add a Form with that `to`, or an append.
- `SOURCE FAILED` / `UNBOUND {{path}}`: the probe could not read the source, or a binding names
  a key the source does not have; use a key listed by `SOURCE OK`.
- `TITLE REPEATED`, `CARD ROOT`, `WORDS`, `LABEL LONG`, `VALUE LONG`: delete the repeat, drop the
  Card, cut the words.

Start from `tile_spec {entry, size}` to get a worked example that passes every check at all sizes.

Outside a turn (building a kit, checking a spec), run the tool against a throwaway home so the real
desktop is untouched:

```sh
t=$(mktemp -d) && HOME=$t OS_LANG=en os-mcp tool render_ui '{"id":"t1","title":"Focus","size":"2x1","spec":{"type":"Metric","props":{"label":"Sessions","icon":"clock","value":"3","est":true}}}'
os-proof spec --size 2x1 --out /tmp/t1.png < spec.json   # an offscreen picture and the layout review
```

Never test against the real `~/artifacts`, and never with an empty `HOME`.

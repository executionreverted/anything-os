---
name: os-tiles
description: Builds desktop tiles on this OS fast and well (live data cards, small apps, dashboards). Use when the user asks to show, track, monitor or control something on the desktop, asks for a widget, dashboard, counter, timer, list or tracker, or wants an existing tile changed, fixed or made prettier; also when writing or testing a tile spec with render_ui, tile_catalog, tile_kit, tile_spec or tile_patch.
---

# Tile builder

A tile is an answer or a small app on the desktop, drawn by the OS in the Paper Instrument look.
Tiles are a layer under the windows: glanceable, quiet at rest, never a document.

## The owner's rules

1. Tiles are a layer under the windows: never reserve room for them beside a window.
2. A window a tile opens floats centred on the current workspace, or the shell switches to the
   workspace it belongs to (the shell does this itself; do not script it).
3. Buttons are icon-first: an `icon` on every key and chip, a short verb label at most.
4. The size fits the content: two lines are a 1x1 or 2x1, never a big tile (the checks enforce it).
5. Responsive tiles: a designed view per size in a `views` map (size -> spec, one shared state;
   a size without its own view uses the nearest smaller one). `spec` is the view at `size`; supply
   at least the smallest size. Each view is checked against the size rule for its size.
6. Catalog widgets first (tile_catalog, tile_kit {entry}, tile_spec), a spec from scratch last.
7. Free bento placement: every tile has its own cell per workspace and the user moves tiles freely
   (holes stay). New tiles take the first free hole; pass render_ui `cell: [col, row]` only when the
   user names a place. `arrange` only when the user asks for another order or size.
8. Media in tiles (coming): images are available (Image, `import_image`); animations, video and 3D
   are not yet.

## Fastest first

1. **A catalog widget as is** (`tile_catalog {query}` -> `tile_kit {entry}`): 72 designed, checked
   widgets (what the user sees in New tile). Search in English or Turkish, by category or size.
2. **A catalog widget with params** (`tile_kit {entry, params, size?, cell?}`): the given params,
   size and plate override the entry's own.
3. **A catalog widget adapted** (`tile_spec {entry, size}`): its render_ui args with views for its
   other sizes. Copy them into render_ui (or render_many) and change only what differs (title, a
   label, a key, the source); the render checks it like any tile. To change a tile already on the
   desktop, `tile_patch {id, ops}` instead (JSON Patch on `/title`, `/size`, `/spec/...`, `/plate`,
   a kit's `/params/<name>`; `from:<id>` copies a tile first).
4. **A kit** (`tile_kit {kit, params}`): checklist, tasks, counter, timer, expenses, habits, notes,
   countdown, weather, stat, links, kanban, reading, calculator, converter, worldclock, nowplaying,
   sysmon, feed, clock, snake, life. Data kits take `collection:<name>`. `tile_recall {query}`
   offers a tile made before.
5. **A recipe** (`render_ui {recipe, fields, source?}`): calendar, agenda, ticker, quote, note, contact.
6. **A spec from scratch** (`render_ui {id, title, size, spec, views, source?, actions?}`), last.
   Several tiles or a dashboard: one `render_many` call with every tile (entry and kit calls
   allowed); its result is the review.

The descriptions of render_ui, tile_kit and tile_catalog are the authority: they are generated from
the code and list every component, prop, kit and limit of the running system.

## Rules the checks enforce

- **Size fits content.** Default 2x1. There is no size above 4x2 / 6x1. Sizes: 1x1, 2x1, 3x1, 2x2, 1x2, 3x2, 4x2, 6x1. Prefer 1x1 and
  2x1; 3x2 and larger only when asked. A tile filled under 60% moves to the smaller size its content
  fits (`FIXED: size ...`), under 40% it is refused. Density budget (lines): 1x1 2, 2x1/1x2 4, 3x1 7,
  2x2 8, 6x1 10, 3x2 12, 4x2 14. At most 40 words; labels at most 18 characters, values at most 10.
- **Icon-first.** Give Metric, Delta, List, Badge, Button and action chips an `icon` from the OS line
  set (Lucide names; `get_design_guide {topic: "tile", full: true}` lists them). Never emoji, never
  a picture used as an icon. Labels are short nouns.
- **One hero, real numbers.** At most one large element (Display, Metric, Ring); a 1x1 or 2x1 tile
  needs none (never a Pattern, Glyph or Display of the title just to have one). Every number comes
  from a `source`, a file the user named (`data_file`) or carries `est: true`. Numbers are heroes
  or KeyValue rows, never inside sentences.
- **Ink is neutral, one red.** Colour only from `tone` (accent, warn, bad), a Gauge/Ring/Progress past
  `warn`, a Chart `highlight`, a Timeline `now` or a Shape accent, at most one per tile. `plate`
  gives a tile its own hue, at most 2 plated tiles per scene. Never colour props.
- **No slop.** No `·` `—` `//` `|` separators, no "01" ornaments, no exclamation marks, at most 3
  text styles, never the current time or date typed as text: bind `{{clock|time}}`,
  `{{clock|day}}`, `{{clock|date}}`.
- **Calm.** Motion is opt-in (`marquee`, `rotate`, `typewriter`, `pulse`; at most two per tile, none
  in a 1x1). A live source refreshes only while the tile is on screen; pick the slowest `every`
  that is still useful (urls 30 s minimum, default 600).
- **No duplicates.** A tile showing what a listed tile shows is refused: update that tile instead.
  Tiles with ids starting `ws-` belong to a workspace.

Components, sources, bindings, operations and expressions: [reference/spec.md](reference/spec.md).
What the platform can and cannot do yet (state machines, Cells, Luau logic): [reference/platform.md](reference/platform.md).

## Testing a tile

In a turn, the render result is the review: read its `FIXED`, `LINT`, `SOURCE OK` / `SOURCE FAILED` /
`UNBOUND` lines and fix with `tile_patch`. Do not preview or screenshot tiles.

Outside a turn (building a kit, checking a spec), run the tool against a throwaway home so the real
desktop is untouched:

```sh
t=$(mktemp -d) && HOME=$t OS_LANG=en os-mcp tool render_ui '{"id":"t1","title":"Focus","size":"2x1","spec":{"type":"Metric","props":{"label":"Sessions","icon":"clock","value":"3","est":true}}}'
os-proof spec --size 2x1 --out /tmp/t1.png < spec.json   # an offscreen picture and the layout review
```

Never test against the real `~/artifacts`, and never with an empty `HOME`.

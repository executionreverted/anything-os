# Spec reference

A spec is an element tree `{"type", "props", "children"}`. Every element also takes `key` (stable;
needed by everything interactive), `min`, `span`, `grow`, `menu` and `when` (an expression; the
element shows only when it is true). Never a Card at the root, never colour props.

## Components

- Layout: Stack (`direction`, `gap`), Grid (12 columns, children take `span`), Card (a labelled
  group inside a tile), Divider.
- Text: Heading, Text, Markdown, Code, Quote, Callout, Badge, Icon, KeyValue, List, Table, Steps,
  Timeline. Text and Heading take the motion options `marquee`, `typewriter` and `pulse`; List takes
  `marquee` and `rotate`, `empty` (the line shown with no items), and `tap` + `do` (a
  press on a row writes its index to a state key, then runs the operations).
- Numbers: Metric (a number and a label), Delta (value against `previous`), Display (dot-matrix
  hero), Gauge, Ring (a value or up to 4 segments), Progress, Rating, Sparkline, Chart (line, bar,
  area, dots; at most 200 points), Heatmap (rows 7 = a contribution calendar).
- Time: Countdown (`to`, `done`; `from`, when the wait began: a 2x1 strip sets the moment, the
  sentence and a bar of the wait gone beside the time left), Agenda (the day or days: `items` `{at, end?, text}`, `empty`),
  Calendar (a month: `month`, `marked` days, `edit: "day"` opens the edit sheet on a pressed day),
  Timer (countdown or stopwatch with its own icon keys; no source needed; `laps: true` adds a lap
  key and lists the laps under the keys on a tall tile; `on_done` operations when a countdown ends;
  `log`, the state list `on_done` appends `"=now"` to: a tall tile marks today's runs and their
  minutes under the keys, or says how to start).
- People and media: Avatar, LinkCard (https), Image (dithered greyscale unless `tone: "color"`;
  `empty` is the line shown while `src` is empty, `edit: "file"` adds the icon key that opens the
  tile's edit sheet at that param, a failed file says "Can't open: name"; `run` with an allowed argv
  makes the picture a key, `label` its tooltip), NowPlaying (for a media
  source; `cover: false` leaves the art out, `idle` is its empty state).
- Generative: Pattern (halftone, hatch, dotfield, rings), Glyph (your own 0/1 bitmap, at most
  16x16, or the OS weather glyph of a code), Shape (hairlines on the 12-column grid).
- Dot grids: Cells (see platform.md): boards, life grids, year dots, `tap` on a dot, `toss`
  (a coin or dice).
- Interactive (each needs a `key`; the value lands in the tile state as `{{state.<key>}}`):
  Checklist, Toggle, Slider, Stepper (a number with minus and plus keys), Segmented (2-5 options),
  Input (`live` follows every key typed, `multiline` is a text area, `cancel` runs on Escape, `do`
  runs after Enter), Button, Keypad (a grid of keys), Form, Records, Actions.
  `on_change: "agent"` also sends the agent one line about the change; use it only when the agent
  must act.
- Skeleton: placeholders while the agent fills a tile.

Exact props: render_ui's description (`* = required`), or `get_design_guide {topic: "tile", full: true}`.
A prop that is not listed there is linted `UNKNOWN PROP` and ignored.

### Button

Exactly one of `prompt` (to the agent), `run` (an allowlisted argv), `do` (operations on the tile
state) or `edit` (open the tile's edit sheet at a param, for a tile that asks for its target).
Give it an `icon`; the label is the tooltip. `align: "start" | "center" | "end"` keeps the key at
its own width at that side of its row; without it the key fills the row.

```json
{"type": "Button", "props": {"key": "plus", "icon": "plus", "label": "One more", "align": "end",
 "do": {"set": {"n": "=state.n + 1"}}}}
```

### Form and Records: lists and boards in the tile

A **Form** keeps its fields (Input, Segmented, Toggle, Slider, Stepper children) in a draft under
its `key`; the save key appends the draft as a record `{...fields, ts}` to the state list `to`, or
saves it into a collection with `to: "@name"`. `submit` is the save key's label, `do` runs after a
save, and **`values`** gives every saved record fields it has no control for (a new card's column,
`done: false`). A Form whose only child is an unlabelled Input draws as **one field with the save
icon key inside it**: the right shape for "add an item".

**Records** lists a state list (`key`, newest first), a collection (`collection` + `items:
"{{records}}"`) or a source's own rows (`items: "{{rows}}"`, neither key nor collection). Options:

| prop | does |
|---|---|
| `fields` | the first is the row's text, the rest small mono; `ts` reads as "5 min ago" |
| `check` | a boolean field the row's tick flips (a tick at the row start) |
| `delete` | an x key on the row |
| `load` | the Form key a pressed row fills, to edit the record |
| `where` | only records whose fields hold these values, `{"status": "Doing"}`; `false` or `null` also matches a missing field; works on state lists and collections |
| `move` | `{field, to: [steps]}`: an arrow key sends the record to the next step; none on the last (a card to the next column) |
| `reorder` | a state list only: an up key moves a row one place up |
| `label` | a head line over the rows with their count (a column's name; on a source's rows, one section of them: `items: "{{= filter(data.rows, r => r.pct)}}"`) |
| `empty` | the line shown with no rows; with `where` or `label` it is one quiet line, not a full empty state |
| `limit` | rows drawn (1 to 50) |

Row keys beyond the x (move, up) show while the pointer is on the row. A list with `reorder` needs
a state list; a `RECORDS` lint means nothing in the tile adds to that key.

A tick list at 2x2, kept in the tile:

```json
{"type": "Stack", "props": {"gap": 8}, "children": [
 {"type": "Form", "props": {"key": "new", "to": "items", "values": {"done": false}}, "children": [
  {"type": "Input", "props": {"key": "text", "placeholder": "Add an item"}}]},
 {"type": "Records", "props": {"key": "items", "fields": ["text"], "check": "done", "delete": true,
  "reorder": true, "limit": 6, "empty": "Nothing on the list"}},
 {"type": "Button", "props": {"key": "clear", "icon": "trash", "label": "Clear the ticked ones",
  "do": {"set": {"items": "=filter(state.items, x => !x.done)"}},
  "when": "len(filter(state.items, x => x.done)) > 0"}}]}
```

The 2x1 view of the same list: `Records` with `check`, `where: {"done": false}`, `limit: 2` beside a
Metric of how many are left. A board: a Form with `values: {"status": "To do"}` and, per column, a
Records with `label`, `where`, `move` and `delete` side by side (a Grid with `span`), and a board
with no cards shows one `empty` line for the board (`when`: `len(state.cards) == 0`).

### Calendar and Agenda

`Calendar` `{month?: "YYYY-MM" (default: this month, live), marked: [dates | unix seconds | day
numbers]}` fills marked days and rings today (numbers when there is room, dots when small).
`Agenda` `{items: [{at, end?, text}], empty}` shows a time column, marks what is on now and draws a
hairline at the current time; `at` is `"09:30"` (today), an ISO date-time or unix seconds, and items
on several days get day headings. For the user's reminders bind both to the `month` catalog entry's
source (`tile_spec {entry: "month"}` shows it): Calendar `marked: "{{items|pluck:at}}"`, Agenda
`items: "{{items|take:2}}"`; 2x1 is today's date beside the next two, 2x2 the month over the next
two, 3x2 the month beside six.

## Live data

`source` is read by the OS while the tile is on screen. Exactly one kind per source. The result
binds as `{{path|filter}}`; the render probes it and answers `SOURCE OK` (with its keys),
`SOURCE FAILED` or `UNBOUND {{path}}`: do not curl a source first. Add `"bloom": true` to an event
feed (new issues, messages) so the tile glows softly once when the news changes.

### url: JSON over https

Every 30 to 86400 s (default 600). `${NAME}` in a header fills from secrets.env at fetch time and is
never stored; never paste a key into a spec; prefer keyless APIs.

```json
{"source": {"url": "https://api.open-meteo.com/v1/forecast?latitude=41&longitude=29&current=temperature_2m", "every": 900},
 "spec": {"type": "Metric", "props": {"label": "Outside", "icon": "thermometer", "value": "{{current.temperature_2m|round}}", "unit": "C"}}}
```

### command: any shell command printing JSON

Every 1 to 86400 s. Other output becomes `{"text"}`. A plain read-only argv (`df`, `uptime`...) runs
as is; any other command shows an ALLOW key on the tile until the user presses it, and runs without
API keys or sudo. Not available while composing a workspace. Prefer `watch` for reads.

```json
{"source": {"command": "printf '{\"n\":%s}' \"$(ls ~/Downloads | wc -l)\"", "every": 60}}
```

### watch: a file, a folder or a read-only program, live

A path under `~` is read again the moment it changes; a folder is `{entries: [{name, dir, size,
modified}], count, files, folders}`, newest first.

```json
{"source": {"watch": "~/Downloads"}}
```

A read-only argv is polled (2 s at least, default 10): playerctl status|metadata|position|volume,
wpctl get-volume|status, pactl get-*, brightnessctl get|info|max, date, uptime, df, free, uname.
**gh** reads GitHub (`gh api /repos/o/r --jq ...`, `gh pr|issue|run|release list --json ...`,
`gh repo view`; no other gh verbs), at least every 120 s, and answers with data saying gh is
missing, signed out or rate limited instead of failing.

```json
{"source": {"watch": ["gh", "api", "/repos/octo/hello", "--jq", "{stars: .stargazers_count}"], "every": 300}}
```

### media: what an MPRIS player plays

`{"media": true, "player": "spotify"}` gives title, artist, art, progress, time, playing and the
toggle (every 1 s). The `nowplaying` kit and the NowPlaying component do it all.

### file: a text or JSON file under ~

Every 5 s at least (default 30); no hidden folders except `~/.config/os/`. A text file is `{text,
lines, tail, count}`, a `.json` file is itself.

```json
{"source": {"file": "~/notes/todo.md"}}
```

### windows: the open windows

`{"windows": true}` gives `{windows: [{class, title, workspace}], count, active}` (every 2 s at
least, default 5).

### collection: records shared by tiles and the agent

`{"collection": "expenses", "where": "slice(data.date, 0, 7) == $month", "sort": "-date",
"limit": 20}` gives `records`, `count`, `total`, `sum.<field>`; it updates whenever anyone writes
the collection (`every` is ignored). `where` reads the record as `data`; `$today`, `$month`, `$year`
are the local date.

```json
{"source": {"collection": "expenses", "where": "slice(data.date, 0, 7) == $month"},
 "spec": {"type": "Metric", "props": {"label": "This month", "value": "{{sum.amount|round}}"}}}
```

### notes: the user's notes vault

`{"notes": "recent"}` gives `{count, notes: [{title, rel, modified}]}`, `"daily"` today's note
`{rel, text, open, done}`, `"graph"` the link graph `{nodes, lines, at}`. Kits `notesrecent`,
`notesdaily` and `notesgraph` build tiles on them; Markdown `[[wikilinks]]` open a note.

### State, clock and tile bindings (no source needed)

- `{{state.<key>}}`: what the user set (a Toggle, a Form's draft `{{state.entry.note}}`, a list).
- `{{clock|time}}`, `{{clock|day}}`, `{{clock|date}}`: live in every tile; bare `{{clock}}` is the
  time. `clock` is reserved: a source field of that name is not reachable.
- `{{updated|ago}}`: a source timestamp as "5 min ago".
- `every` on the tile (not the source) is a tile clock: see platform.md.

The clipboard is never a source (use the `paste` operation).

Bindings: `{{path|filter}}` with dots and `[index]`; exactly `"{{path}}"` passes the raw value (a
List's items). Filters: round, fixed:N, pct, take:N, tail:N, pluck:key, last, max, min, sum, abs,
sign, upper, time, day, date, ago, weather, weather_icon. `{{= expr }}` computes text with an
expression (below).

## Next steps and keys

- `actions`: one row of 1-3 verb chips (Reply, Snooze, Summarize), each `{label, icon?}` and one of
  `prompt` (goes to the agent with the tile referenced), `url`, `file`, `copy`, `refresh: true`,
  `run`. `menu`: up to 6 right-click items (`ask` instead of `run`). Destructive: `danger: true` with
  `confirm`.
- `run` is an argv array the OS runs on click, no shell and no bindings, from an allowlist
  (playerctl, wpctl, pactl, brightnessctl, notify-send, xdg-open https, a few os-ctl verbs, focus a
  workspace or window, the core apps). Anything else is refused; the full list is in render_ui's
  description.
- `acts` (render_ui): the tile's named actions for `tile_act`, so the agent can add, toggle or
  remove an item, or run state operations, later: `{"add": {"about": "...", "list": "items", "op":
  "add"}}`. Declare them on any tile that holds a list.

## Operations (`do`): small apps without the agent

A Button's, Keypad key's, chip's, Input's or List row's `do` is one operation or a list (at most
12) applied to the tile's state in order; all or nothing.

- State: `{"set": {"n": "=state.n + 1"}}`, `{"toggle": "lights"}`, `{"clear": "expr"}`,
  `{"append": "log", "value": "=now"}`, `{"remove": "log", "at": -1}`, `{"submit": "entry", "to":
  "notes"}` (a Form's draft becomes a record), `{"load": "entry", "from": "notes", "at": 2}`.
- Collections: `{"submit": "entry", "to": "@expenses"}`, `{"insert": ...}`, `{"update": ...}`,
  `{"delete": ...}`.
- Bridges: `copy`, `paste` (the clipboard into the state on a key press), `notify`, `open` (https),
  `launch` (an app id), `focus` (a window class), `write` (a line appended to a file under ~; the
  user allows it once per tile and file), `run` (allowlisted argv), `ask` (a prompt to the agent),
  `download` (an http(s) link or "clipboard", `kind` audio or video, into ~/Downloads/Media),
  `cancel_download` (a job id), `scroll` (open an artifact by id), `note` (open a vault note by its
  path), and `{"key": "space"}` (hand a key to the tile's logic).

## Expressions

A string starting with `=` in an operation, `{{= ... }}` in text, and `when` are expressions: pure,
no programs, no files, no loops.

- Values: numbers, `'text'`, true, false, null, lists `[1, state.n]`; `state.a.b`, `state.list[0]`,
  `state['my-key']`, `data.current.temp` (the source), `now` (unix seconds).
- Operators: `+ - * / %` (`+` joins text), comparisons, `&& || !`, `cond ? a : b`.
- Functions: eval and calc (arithmetic and units in a string), len, num, str, round, floor, abs,
  min, max, sum (a list, optionally a field), fixed, slice, last, join, upper, if, mod (never
  negative), includes, keys, values, random (seeded by the moment), map and filter (`x => expr`),
  today and month (the items of the local day or month), streak (consecutive days up to today).
- null counts as 0 in arithmetic and "" in text.

## Collections

Data that outlives a tile or is shared by several (expenses, habits, a reading list) goes into a
collection: `collection_create {name, fields}` (text, number, bool, date, datetime, enum(a,b),
ref(collection); required, default today/now), then tiles bind to it with a collection source and
write with a Form `to: "@name"` or the collection operations. A Records on a collection takes
`collection` and `items: "{{records}}"`; its tick, move and delete keys change the records by id.

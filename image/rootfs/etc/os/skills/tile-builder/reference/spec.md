# Spec reference

A spec is an element tree `{"type", "props", "children"}`. Every element also takes `key` (stable;
needed by everything interactive), `min`, `span`, `grow`, `menu` and `when` (an expression; the
element shows only when it is true). Never a Card at the root, never colour props.

## Components

- Layout: Stack (`direction`, `gap`), Grid (12 columns, children take `span`), Card (a labelled
  group inside a tile), Divider.
- Text: Heading, Text, Markdown, Code, Quote, Callout, Badge, Icon, KeyValue, List, Table, Steps,
  Timeline.
- Numbers: Metric (a number and a label), Delta (value against `previous`), Display (dot-matrix
  hero), Gauge, Ring (a value or up to 4 segments), Progress, Rating, Sparkline, Chart (line, bar,
  area, dots; at most 200 points), Heatmap.
- Time: Countdown (`to`), Agenda (the day), Calendar (a month), Timer (countdown or stopwatch with
  its own keys; no source needed).
- People and media: Avatar, LinkCard (https), Image (dithered greyscale unless `tone: "color"`),
  NowPlaying (for a media source).
- Generative: Pattern (halftone, hatch, dotfield, rings), Glyph (your own 0/1 bitmap, at most
  16x16), Shape (hairlines on the 12-column grid).
- Interactive (each needs a `key`; the value lands in the tile state as `{{state.<key>}}`):
  Checklist, Toggle, Slider, Segmented (2-5 options), Input, Button, Keypad (a grid of keys), Form
  (a draft of fields saved as a record), Records (a list of records: load, delete, check), Actions.
  `on_change: "agent"` also sends the agent one line about the change; use it only when the agent
  must act.
- Skeleton: placeholders while the agent fills a tile.

Exact props: render_ui's description (`* = required`), or `get_design_guide {topic: "tile", full: true}`.

## Live data

`source` is polled by the OS while the tile is on screen:

- `{"url": "https://...", "every": 600, "headers": {"X-Key": "${MY_KEY}"}}`: JSON (every 30-86400 s).
- `{"command": "a shell command printing JSON", "every": 60}`: other output becomes `{"text"}`
  (every 1-86400 s). Not available while composing a workspace.
- `{"media": true, "player": "spotify"}`: what an MPRIS player plays (title, artist, art,
  progress, time, playing, toggle ...); the `nowplaying` kit does it all.
- `{"file": "~/notes/todo.md", "every": 30}`: a text file under ~ as `{text, lines, tail, count}`, a
  .json file as itself (every 5 s minimum; no hidden folders except ~/.config/os/).
- `{"windows": true}`: the open windows `{windows: [{class, title, workspace}], count, active}`
  (every 2 s minimum, default 5).
- `{"collection": "expenses", "where": "slice(data.date, 0, 7) == $month", "sort": "-date",
  "limit": 20}`: records, count, total, `sum.<field>`; updates whenever anyone writes it.

Exactly one kind per source. The clipboard is never a source (use the `paste` operation).

`${NAME}` fills from secrets.env at fetch time and is never stored: never paste a key into a spec.
Prefer keyless APIs. Do not curl a source first: render_ui probes it and answers `SOURCE OK` (with
its keys), `SOURCE FAILED` or `UNBOUND {{path}}`.

Bindings: `{{path|filter}}` with dots and `[index]`; exactly `"{{path}}"` passes the raw value (a
List's items). Filters: round, fixed:N, pct, take:N, tail:N, pluck:key, last, max, min, sum, abs,
sign, upper, time, day, date, ago, weather, weather_icon. `{{clock|time}}`, `{{clock|day}}`,
`{{clock|date}}` are live in every tile; `{{updated|ago}}` turns a timestamp into "5 MIN AGO".
`{{= expr }}` computes text with an expression (below).

## Next steps and keys

- `actions`: one row of 1-3 verb chips (Reply, Snooze, Summarize), each `{label, icon?}` and one of
  `prompt` (goes to the agent with the tile referenced), `url`, `file`, `copy`, `refresh: true`,
  `run`. `menu`: up to 6 right-click items (`ask` instead of `run`). Destructive: `danger: true` with
  `confirm`.
- `run` is an argv array the OS runs on click, no shell and no bindings, from an allowlist
  (playerctl, wpctl, pactl, brightnessctl, notify-send, xdg-open https, a few os-ctl verbs, focus a
  workspace or window, the core apps). Anything else is refused; the full list is in render_ui's
  description.

## Operations (`do`): small apps without the agent

A Button's, Keypad key's, chip's or Input's `do` is one operation or a list (at most 12) applied to
the tile's state in order; all or nothing.

- State: `{"set": {"n": "=state.n + 1"}}`, `{"toggle": "lights"}`, `{"clear": "expr"}`,
  `{"append": "log", "value": "=now"}`, `{"remove": "log", "at": -1}`, `{"submit": "entry", "to":
  "notes"}` (a Form's draft becomes a record), `{"load": "entry", "from": "notes", "at": 2}`.
- Collections: `{"submit": "entry", "to": "@expenses"}`, `{"insert": ...}`, `{"update": ...}`,
  `{"delete": ...}`.
- Bridges: `copy`, `paste` (the clipboard into the state on a key press; the clipboard is never a
  source), `notify`, `open` (https), `launch` (an app id), `focus` (a window class), `write` (a line
  appended to a file under ~; the user allows it once per tile and file), `run` (allowlisted argv),
  `ask` (a prompt to the agent).

## Expressions

A string starting with `=` in an operation, `{{= ... }}` in text, and `when` are expressions: pure,
no programs, no files, no loops.

- Values: numbers, `'text'`, true, false, null, lists `[1, state.n]`; `state.a.b`, `state.list[0]`,
  `state['my-key']`, `data.current.temp` (the source), `now` (unix seconds).
- Operators: `+ - * / %` (`+` joins text), comparisons, `&& || !`, `cond ? a : b`.
- Functions: eval (arithmetic in a string), len, num, str, round, floor, abs, min, max, sum, fixed,
  slice, last, join, upper, today (the items of the local day). More are coming: see platform.md.
- null counts as 0 in arithmetic and "" in text.

## Collections

Data that outlives a tile or is shared by several (expenses, habits, a reading list) goes into a
collection: `collection_create {name, fields}` (text, number, bool, date, datetime, enum(a,b),
ref(collection); required, default today/now), then tiles bind to it with a collection source and
write with a Form `to: "@name"` or the collection operations.

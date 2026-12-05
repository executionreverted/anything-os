# What the tile platform can do

The platform grows. A feature marked "coming" is not in the running system until render_ui's or
tile_kit's description names it. Check the description first; never send a prop or source kind the
description does not list (the checks lint or refuse it).

## Available

- Kits, catalog widgets, patches, recall, recipes, specs, `render_many`, `tile_act` (SKILL.md).
- Sources: url, command, watch (files, folders, read-only programs, gh), media, file, windows,
  collection, notes (spec.md, "Live data").
- Tile state and operations (`do`): small apps that work without the agent: counters, calculators
  (Keypad + `eval`/`calc`), forms with records, tick lists, boards, timers, links.
- Expressions: `=` values, `{{= ... }}` text and `when`; the function list is in spec.md.
- Collections shared by tiles and the agent.
- Controller keys: `run` with an allowlisted argv (media, volume, brightness, notifications, focus).
- **Cells:** a dot-matrix grid drawn from state or data (a game board, a life grid, a year of days):
  `{"type": "Cells", "props": {"cols": 20, "rows": 12, "points": "{{state.snake}}", "layers":
  [{"points": "{{= [state.food]}}", "tone": "action"}]}}`; or `cells` rows (`["#..o", ...]` or
  arrays of 0/1); at most 64 a side and 2048 cells. `tap: "cell"` with `do` writes the clicked
  dot's `[x, y]` to state, then runs the operations; `toss: "coin" | "dice"` with `face`, `at`
  (`=now`) and `word` draws a coin that spins or dice that roll. A lit action cell counts as the
  tile's one red.
- **Tile programs:** a tile clock (`every {ms, do, while}`, at most 15 ticks a second) and key
  bindings (`keys`: up, down, left, right, space, enter, backspace, tab, a-z, 0-9; never Escape or
  Ctrl/Alt/Super) that apply operations or go to `logic`: a small Luau program defining
  `tick(state, dt)` and/or `key(state, k)` that returns the new state. Sandboxed: only math, string,
  table, bit32 and utf8; no io, os or require; read-only globals; 16 KB of source, 4 MB, 200k steps
  and 8 ms per call. It runs once when rendered (an error refuses the tile); at run time an error
  stops the tile and says why. A program runs while the tile is focused (clicked) or open; Escape
  lets go. `autoplay: true` lets an ambient tile (a simulation, a clock face) tick by itself while
  it is on screen (half rate on Lean, never on Turbo); the user can turn it off in the tile's menu;
  leave it out for games that wait for keys. Use logic only for what operations cannot say well (a
  game's rules, a simulation). Kits `snake` and `life` are ready-made examples.
- **Responsive views:** `views` {size: spec} with shared state, source and logic; a size without
  its own view uses the nearest smaller one; the switch fades in.
- **Edit sheet:** every tile has one (Edit... first in its menu): a kit's params, a picture's file,
  a calendar day's reminders. A Button or Image with `edit` opens it at a param; use it for a tile
  that asks the user for its target (a repo, a file).
- **Window rule for tiles:** a window a tile opens (launch, open) floats centred on the current
  workspace; if it opens on another workspace the OS switches there.

## Coming

- **Media:** animations, video and 3D in tiles (still images work today).

## Lean tier

Every live thing costs on Lean machines (software rendering). A tile clock or a fast source keeps
the shell awake: use the slowest rate that works, stop ticking when nothing moves (a paused game, a
finished timer), and prefer `watch` (it wakes only on change) over polling.

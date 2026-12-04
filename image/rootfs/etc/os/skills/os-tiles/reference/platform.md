# What the tile platform can do

The tile platform is growing. A feature marked "coming" is being built: it is not in the running
system until render_ui's or tile_kit's description names it. Check the description first; never
send a prop or source kind the description does not list (the checks refuse it).

## Available

- Kits, patches, recall, recipes, specs, `render_many` (SKILL.md).
- Sources: url, command, media, file, windows, collection (spec.md).
- Tile state and operations (`do`): small apps that work without the agent: counters, calculators
  (Keypad + `eval`), forms with records, checklists, timers, links.
- Expressions: `=` values, `{{= ... }}` text and `when` with eval, len, num, str, round, floor, abs,
  min, max, sum, fixed, slice, last, join, upper, today.
- Collections shared by tiles and the agent.
- Controller keys: `run` with an allowlisted argv (media, volume, brightness, notifications, focus).
- **More expression functions:** `[a, b]` lists, if, mod (never negative: wraps a grid), includes,
  keys, values, random (seeded by the moment, so a test can replay it), map and filter (`x => expr`).
- **`watch` sources:** a file or folder followed the moment it changes (`{"watch": "~/Downloads"}`
  gives `{entries: [{name, dir, size, modified}], count, files, folders}`, newest first), or a
  read-only command (`{"watch": ["df", "-h", "/"], "every": 10}`, every 2 s at least; only reading
  programs: playerctl, wpctl, pactl, brightnessctl, date, uptime, df, free, uname).
- **Cells:** a dot-matrix grid drawn from state or data (a game board, a life grid, a year of days):
  `{"type": "Cells", "props": {"cols": 20, "rows": 12, "points": "{{state.snake}}", "layers":
  [{"points": "{{= [state.food]}}", "tone": "action"}]}}`; or `cells` rows (`["#..o", ...]` or
  arrays of 0/1); at most 64 a side and 2048 cells.
- **Tile programs:** a tile clock (`every {ms, do, while}`, at most 15 ticks a second) and key
  bindings (`keys`: up, down, left, right, space, enter, backspace, tab, a-z, 0-9) that apply
  operations or go to `logic`: a small Luau program defining `tick(state, dt)` and/or
  `key(state, k)` that returns the new state. Sandboxed: only math, string, table, bit32 and utf8;
  no io, os or require; read-only globals; 16 KB of source, 4 MB, 200k steps and 8 ms per call. It
  runs once when rendered (an error refuses the tile); at run time an error stops the tile and says
  why. A program runs only while the tile is focused (clicked) or open; Escape lets go. Use logic
  only for what operations cannot say well (a game's rules, a simulation). Kits `snake` and `life`
  are ready-made examples.
- **Responsive views:** `views` {size: spec} with shared state, source and logic; a size without
  its own view uses the nearest smaller one; the switch fades in.
- **Window rule for tiles:** a window a tile opens (launch, open) floats centred on the current
  workspace; if it opens on another workspace the OS switches there.

## Coming

- **Free bento placement:** explicit cells per workspace instead of the OS placing tiles.
- **Media:** animations, video and 3D in tiles (still images work today).
- **Catalog widgets as kits:** today, progress, moon, ring, volume, launch, sticky.

## Lean tier

Every live thing costs on Lean machines (software rendering). A tile clock or a fast source keeps
the shell awake: use the slowest rate that works, stop ticking when nothing moves (a paused game, a
finished timer), and prefer `watch` (it wakes only on change) over polling.

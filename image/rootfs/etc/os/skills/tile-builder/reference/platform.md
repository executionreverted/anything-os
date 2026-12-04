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

## Coming

- **More expression functions:** if, mod (never negative: wraps a grid), includes, keys, values,
  random (seeded per tick so a test can replay it), map and filter (`x => expr`).
- **`watch` sources:** a file or folder followed the moment it changes (`{"watch": "~/Downloads"}`
  gives entries newest first), or a read-only command (`{"watch": ["df", "-h", "/"], "every": 10}`;
  only reading programs: playerctl, wpctl, pactl, brightnessctl, date, uptime, df, free, uname).
- **Cells:** a dot-matrix grid drawn from state or data (a game board, a life grid, a year of days):
  `{"type": "Cells", "props": {"cols": 20, "rows": 12, "points": "{{state.snake}}", "layers":
  [{"points": "{{state.food}}", "tone": "action"}]}}`; at most 64 a side and 2048 cells.
- **Tile programs:** a tile clock (`every`) and key bindings (`keys`: up, down, left, right, space,
  enter, backspace, tab) that apply operations, and `logic`: a small Luau program defining
  `tick(state, dt)` and/or `key(state, k)` that returns the new state. Sandboxed: only math, string,
  table, bit32 and utf8; no io, os or require; 16 KB of source, a step budget and an 8 ms limit per
  call. Use logic only for what operations cannot say well (a game's rules, a simulation).
- **Responsive views:** `views` {size: spec} with shared state, nearest smaller view as fallback.
- **Free bento placement:** explicit cells per workspace instead of the OS placing tiles.
- **Media:** animations, video and 3D in tiles (still images work today).
- **Catalog widgets as kits:** today, progress, moon, ring, volume, launch, sticky.
- **Window rule for tiles:** a window a tile opens floats centred on the current workspace, or the
  OS switches to the workspace it belongs to.

## Lean tier

Every live thing costs on Lean machines (software rendering). A tile clock or a fast source keeps
the shell awake: use the slowest rate that works, stop ticking when nothing moves (a paused game, a
finished timer), and prefer `watch` (it wakes only on change) over polling once it lands.

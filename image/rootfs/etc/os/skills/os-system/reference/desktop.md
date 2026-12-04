# The desktop: windows, tiles, workspaces, shortcuts

## Layers

From the bottom: the light field (os-backdrop), the desktop tiles (os-shell), the windows, then the
top bar and the Island. Tiles are a layer under the windows: there is no tile column or reserved
region, windows cover tiles and the user sees the tiles when the windows are out of the way. Keep
tiles glanceable; never try to place a tile "next to" a window.

Windows tile by default (Hyprland dwindle, Omarchy-style keys). Dialogs, portals, polkit and keyring
prompts, file pickers, Settings and small utilities float centred. Super+V floats or tiles the active
window, Super+S drops the scratchpad terminal.

A window opened from a tile floats centred on the current workspace; one that opens on another
workspace makes the shell switch there.

Tiles sit on a 6-column grid where each has its own cell per workspace; the user drags them anywhere
(holes stay), resizes them from the grip (the top-left corner stays) and nudges the selected or last
clicked tile with Super+Alt+arrows. Tiles in the way move down.

Coming (not merged yet): media (animation, video, 3D) in tiles.
Do not script any of it yourself. Tile rules: the `os-tiles` skill.

## Workspaces

Workspaces 1-9 are intent workspaces defined in TOML: defaults in `/etc/os/workspaces/` (work 1,
focus 2, fun 3), the user's own and overridden ones in `~/.config/os/workspaces/`. A definition has a
`brief` (what it is for), `label`, `icon`, `hue` (a plate), `[layout] mode` (tiled, monocle or
floating), `[[apps]]` from the allowlist `/etc/os/workspaces/apps.toml`, `[browser] urls`, and
`[tiles]` (policy agent or fixed, `compose_hint`, `show_global`, `web`, `local`, `hints`).

Each workspace has a `type`: `tiles` (a tile board like Home: on entry its tiles are composed, global
tiles show when `show_global` says so, no app is launched) or `apps` (its `[[apps]]` open on entry
and tile into the layout; the desktop shows no tiles and nothing is composed; its own tiles are kept
hidden). Without the key, policy none plus apps reads as `apps`, anything else as `tiles`. Switching
type changes only that key. Tile ids of a workspace start with `ws-`; leave them to their workspace.

The agent never writes these files: `workspace_update` proposes a change (brief, label, type, hints,
URLs, refresh, enabled, hue) and `workspace_create` proposes a new one on a free number; the user accepts
or rejects in the shell. Apps, web access and local data are consent settings the user sets in
Settings > Workspaces. `workspace_refresh` recomposes a workspace on its next visit.

## Shortcuts

Every system shortcut is a row of `/etc/os/hypr/binds.lua` with an id `group.name`. The user's
changes live in `~/.config/os/keybinds.json`; change them with `shortcut_set` after `shortcuts`
(never edit binds.lua). Keys are `"MODS + KEY"` (SUPER, CTRL, ALT, SHIFT + an xkb name). Super+/
or Super+K shows the live sheet.

| id | default |
|---|---|
| apps.terminal / apps.browser / apps.files | Super+Return / Super+B, Super+Shift+Return / Super+Shift+F |
| apps.launcher / apps.settings / apps.keys | Super+Space / Super+comma / Super+slash, Super+K |
| apps.conversations / capture.ask | Super+Shift+A / Super+A |
| apps.scratchpad / window.to_scratchpad | Super+S / Super+Alt+S |
| window.close / fullscreen / maximize | Super+W, Super+Q / Super+F / Super+Alt+F |
| window.float / split / pseudo / pin / minimize | Super+V / Super+J / Super+P / Super+O / Super+M |
| window.focus / move / resize (arrows) | Super / Super+Shift / Super+Ctrl + arrows |
| window.narrower / wider / shorter / taller | Super + the two keys right of 0, with Shift for height |
| window.drag / drag_resize | Super + left / right mouse |
| window.switch | Alt+Tab |
| workspace.go / send / send_silent (1-9) | Super / Super+Shift / Super+Alt+Shift + digit |
| workspace.next / prev / last / overview | Super+Tab / Super+Shift+Tab / Super+Ctrl+Tab / Super + the key left of 1 |
| capture.shot_region / shot_full / shot_window | Print / Shift+Print / Super+Print |
| capture.record / clipboard / emoji | Super+Shift+R / Super+Ctrl+V / Super+period |
| system.lock / system.power | Super+L / Super+Escape |
| media.* | the hardware keys (volume, mic, brightness, play, next, prev) |

`shortcut_set` also adds the user's own shortcuts: `{name, keys}` plus one of `command` (a shell
command), `osctl` (an os-ctl verb) or `ask` (a prompt the agent receives). Keys another shortcut
holds are refused unless `replace: true`.

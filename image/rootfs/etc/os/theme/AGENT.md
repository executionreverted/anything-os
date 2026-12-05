# os-theme: reference for the OS agent

The system look (everything outside our GPUI apps: Hyprland borders/gaps/rounding, GTK/Qt apps,
cursor, icons, notifications, image/video/PDF viewers, text editor, lock screen, idle,
bash prompt/ls colours, fastfetch, console, GRUB, Firefox) comes from one theme. Only you change it,
and only when the user asks for a look change in plain language. There is no settings UI for it; do not tell the user to edit files.

- Shipped defaults: `/etc/os/theme/theme.toml` (read only)
- User overrides: `~/.config/os/theme.toml` (written only by `os-theme set`; never edit it by hand)
- Every `set`/`apply`/`reset` first copies the previous override file to `~/attic/<unix-secs>-theme/`
  (`theme.toml` + `.attic.json`). To undo: `os-theme reset` or `set` the old values from that backup.

## Commands (output is KEY=VALUE lines, errors go to stderr as `error: ...`)

| command | does | exit |
|---|---|---|
| `os-theme get [KEY...]` | effective values | 0, 2 unknown key |
| `os-theme set KEY=VALUE ...` | validate all, back up, write, apply (`--no-apply` to only write) | 0, 2 invalid |
| `os-theme apply` | re-render everything, reload live (Hyprland, cursor, hypridle, hyprsunset) | 0 |
| `os-theme reset` | back up, drop all overrides, apply | 0 |
| `os-theme diff` | `KEY=VALUE<TAB>default=VALUE` for each override | 0 |
| `os-theme keys` | schema: `KEY<TAB>TYPE<TAB>RANGE` | 0 |

`set`/`apply` print `changed=N`, `system=ok|skipped|failed` (system targets go through passwordless
sudo; GRUB changes show at next boot) and `reloaded=...`. GTK/Qt/Firefox apps and the viewers pick changes up
when restarted; the bash prompt in new shells.

## Keys

| key | type | affects |
|---|---|---|
| `bg` | color | window/desktop background, lock screen, notifications, GRUB background |
| `tile` | color | the window body (os-files' tone ladder): GTK windows, header bars, status bars, popovers, lock input field |
| `edge` | color | inactive window border, hairlines |
| `edge_lit` | color | active window border, notification edge, lock input outline, selection |
| `key` | color | key-like surfaces (tooltips, Qt buttons, a latched GTK header key, the text editor's current line) |
| `key_hover` | color | a hovered key (GTK header keys); derived from `key` and `text` when a palette leaves it out |
| `raised` | color | the raised pane on the window body (os-files' main pane): GTK views and cards, the text editor's page; derived from `tile` and `key` when a palette leaves it out |
| `text` | color | primary text; also GTK "accent" (switches, suggested buttons are white, not coloured) |
| `muted` | color | secondary text, notification app name, GRUB menu items, prompt user |
| `faint` | color | tertiary text, separators, unlit dots |
| `accent` | color | the alarm red: errors, critical notifications, lock failure, failed-command prompt arrow, GRUB selection |
| `font_sans` / `font_mono` | font | UI text / labels, terminal, lock clock (must be installed: `fc-list : family`) |
| `font_size` / `font_mono_size` | int 6-24 | base sizes in pt |
| `radius` | int 0-32 | window and notification corner radius (GPUI apps use 6) |
| `border` | int 0-4 | window border width |
| `gaps_in` / `gaps_out` | int 0-40 / 0-80 | tiling gaps |
| `window_opacity` | int 50-100 | percent; the glass of our app windows (terminal, files, settings, agents) and shell panels; lower lets the desktop light show through (Lean stays a little more opaque, Full blurs behind windows) |
| `gtk_theme` | installed GTK theme | base GTK3 theme (default `adw-gtk3`; `adw-gtk3-dark` for the dark themes) |
| `icon_theme` | installed icon theme | default `OS-Mono` (gray folders and key-plate app icons over Adwaita) |
| `cursor_theme` / `cursor_size` | installed cursor theme / int 16-64 | pointer |
| `idle_dim` / `idle_lock` / `idle_screen_off` / `idle_suspend` | int seconds, 0 = never | hypridle: dim the backlight, lock (without an account password the lock opens with Enter and says so), screen off, suspend (on battery only) |
| `idle_ambient` | int seconds, 0 = never | hypridle: the shell's ambient face (dot clock, next event, top activity, weather); only when it comes before the lock and the screen off; any input wakes the desktop |
| `night_light` / `night_temp` | int 0-1 / int 2500-6000 K | night light (hyprsunset) on/off and warmth |
| `night_start` / `night_end` | `sunset` / `sunrise` or HH:MM | night light schedule; sun times come from the system time zone |
| `ansi_0` ... `ansi_15` | color | 16-colour terminal palette (Linux console, CLI tools). 1 and 9 = accent |

## Rules of the aesthetic (Paper Instrument: Teenage Engineering + Nothing dots)

- The colour theme is a whole palette, picked in Settings > Appearance (Paper, Graphite, Signal: settings.json
  `"theme"`); picking one writes `bg tile edge edge_lit key key_hover raised text muted faint accent gtk_theme` here together.
  A user asking for "light" or "dark" gets a theme switch, not hand-edited greys.
- Surfaces and inks stay neutral (warm paper greys or graphite). Colour has roles: the action orange, the
  agent blue, the alarm red (`accent`). Never add decorative colour to these keys.
- No gradients, glow or wallpapers. Flat surfaces, 1 px seams; paper lifts with a soft shadow, not blur.
- Mono uppercase labels (Geist Mono), Geist for reading text. One small radius everywhere.
- Prefer small, reversible changes; tell the user what changed in one line.
- App icons follow the theme on their own: `os-icons` redraws every app's icon (also apps installed later)
  in grays from `edge_lit` to `text` on a `key` plate whenever the theme or the installed apps change.

## Examples

```sh
os-theme get accent radius                 # accent=#c21d15  radius=6
os-theme set accent=#a8180f ansi_1=#a8180f ansi_9=#a8180f   # "a deeper alarm red"
os-theme set radius=8 gaps_out=12          # "tighter, less rounded windows"
os-theme set font_mono="IBM Plex Mono"     # fails with exit 2 unless the font is installed
os-theme diff                              # what differs from the shipped look
os-theme reset                             # back to the shipped look
```

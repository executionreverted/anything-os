# Verbs

## os-mcp tools

In the shell's agent they are MCP tools. From any shell: `os-mcp tool <name> '<json args>'` prints the
tool's text result (exit 1 and the error on stderr when it fails). The tool's full description and
schema is what `tools/list` returns; the names:

- Tiles: `tile_kit`, `tile_patch`, `tile_recall`, `render_ui`, `render_many`, `remove_ui`, `list_ui`,
  `select`, `retire`, `restore_batch`, `edit_many`, `append_item`, `history`, `revert`, `arrange`,
  `desktop_snapshot`, `desktop_revert`, `show`, `import_image`, `get_design_guide`, `preview` (decks)
- Decks: `create_deck`, `update_slide`, `get_deck`, `play_deck`, `export_deck`
- Scrolls (documents to read at leisure, versioned in `~/artifacts/docs/<id>/`): `artifact_create`
  (opens it as a scroll unless `show: false`), `artifact_update` (whole `markdown` or `patch` find/replace;
  an open scroll follows live), `artifact_list`, `artifact_read`, `artifact_show`, `artifact_delete` (attic)
- Talking to the user: `offer_choices` (2-4 chips instead of a question), `notify`, `activity` (Live
  Activity in the Island), `set_light`
- Time: `remind`, `list_reminders`, `cancel_reminder`, `day_note`, `focus_start` / `focus_stop` (a focus
  session the user asks for: do not disturb, time left in the bar; while it runs, do not interrupt)
- Windows and apps: `windows`, `window`, `window_close` (asks), `open` (https and the core apps),
  `open_any` (asks)
- Machine: `system` (info, volume, mute, brightness, lock), `suspend` (asks), `health`, `see_screen`
  (asks), `clipboard_read` (asks), `clipboard_write`
- Files: `save` (visible home folders), `save_anywhere` (asks), `discard`, `list_attic`, `restore`
- Media from the web (yt-dlp: YouTube, SoundCloud and more): `media_info` (reads, downloads nothing),
  `media_download` (asks; audio or video into ~/Downloads/Media as a background job), `media_jobs`
  (progress; `cancel` stops one)
- Video: `video_edit` (asks; opens a proposed cut, an os-cut edit list, in the video editor for the
  user to review and export; renders nothing itself)
- Look and keys: `theme`, `theme_reset` (asks), `shortcuts`, `shortcut_set` (asks)
- Memory: `memory_save`, `memory_search`, `memory_update`, `memory_forget`
- Collections (typed records shared by tiles): `collection_create`, `collection_query`,
  `collection_upsert`, `collection_delete`
- Automations: `rule_create`, `rule_list`, `rule_update`, `rule_delete`, `rule_test`
- Settings sections for installed apps: `settings_section_add`, `settings_section_list`, `settings_section_remove`
- Bays (isolated repo copies for coding tasks, [bays.md](bays.md)): `bay_create`, `bay_list`, `bay_status`,
  `bay_diff`, `bay_land`, `bay_discard` (asks)
- Workspaces: `workspace_update`, `workspace_create` (proposals; a new one comes whole: brief, `agent`
  instructions, catalog `tiles`, `apps` with `columns`, `urls`, after the questions in desktop.md),
  `workspace_refresh`

"(asks)": the shell asks the user before it runs (the `os_*` permissions in /etc/os/opencode.json).
Through `os-mcp tool` there is no such prompt: get the user's yes first.

Other os-mcp subcommands: `os-mcp tile-export <id>` (writes `~/Documents/Tiles/<id>.tile`),
`os-mcp tile-import --plan <file>` (what a .tile would do, JSON), `os-mcp tile-revert <id> <version>`,
`os-mcp desktop-revert <snapshot>`, `os-mcp --caps`.

## os-ctl (the running shell)

`os-ctl prompt | settings | new | heartbeat | connect` (open the composer, Settings, a new
conversation, run a heartbeat, reconnect the agent) · `launcher [clipboard|emoji]` · `keys` (shortcut
sheet) · `overview` · `sessions` · `onboarding` · `say <text>` (a prompt to the agent) ·
`shot region|full|window` · `ask` · `rec [toggle|start --geo "X,Y WxH" [--audio off|mic|system]|pause|resume|stop]` ·
`clip clear` · `volume up|down|mute` · `mic mute` · `brightness up|down` · `media play|next|prev` ·
`power [lock|suspend|logout|reboot|poweroff]` (ask first) · `minimize` · `restore <class>` ·
`switch next|prev|commit|cancel` · `rules run <id>` · `tile import <file.tile>|export <id>` ·
`activity start|update <id> --kind K --title T [--progress 0..1] [--ends-at TIME] [--glyph G] [--plate HUE] [--action LABEL=VERB]... | end <id> | expand` ·
`away show [minutes]`.

## os-theme (the system look)

`os-theme get [KEY...]`, `set KEY=VALUE ... [--no-apply]`, `unset KEY ... [--no-apply]`, `apply`,
`reset`, `diff`, `keys`. Output is `KEY=VALUE` lines; exit 2 means a validation error (the message says
which key). Every set, unset, apply and reset backs up the previous overrides to `~/attic`. Read
`/etc/os/theme/AGENT.md` before the first change.

Colour themes (theme files): `os-settings theme-list`, `os-settings theme NAME` (switch), `os-settings
theme-new [FROM]` (a documented copy in `~/.config/os/themes`), `os-settings theme-resolve [NAME]
[--os-theme|--toml]` (a theme with its chain applied). The `theme` tool's `themes`, `use`, `new` and
`resolve` actions run the same.

## os-settings

`os-settings <section>` opens Settings on a section: network, bluetooth, display, sound, uisounds,
appearance, input, power, notifications, datetime, language, apps, workspaces, shortcuts, agent,
permissions, user, data, updates. Send the user there for consent settings (workspace apps and web
access, permissions, API keys).

## hyprctl (read-only unless the user agreed)

`hyprctl -j clients`, `monitors`, `workspaces`, `activeworkspace`, `activewindow`, `devices`,
`binds`, `getoption <name>`, `version`, `configerrors`. `hyprctl dispatch` and `hyprctl keyword`
change the live session (the OS agent's harness asks the user for them); the `window` tool is
the safer way to act on a window. Hyprland 0.57 uses Lua dispatchers:
`hyprctl dispatch "hl.dsp.focus({ workspace = 2 })"`. Always address workspaces by id.

## os-ws (workspaces daemon, terminal only)

The OS agent's harness blocks `os-ws`; it uses the workspace tools. In a terminal, read-only:
`os-ws --json status`, `os-ws list`, `os-ws show <name>`, `os-ws log -n 50`, `os-ws budget`.

## Scroll or chat reply

A scroll is for a finished piece of reading the user asked for: a research result ("research X"), a
document or report, a summary (the daily summary, the morning brief), a list of findings, a plan.
Write it with `artifact_create`, then say one short sentence in chat; do not repeat the document.
Short answers stay in chat. To change a document, `artifact_update` it (a new version) instead of
making a new one; `artifact_list` finds it.

Never during coding or project work. When you are working in a repo or project folder (writing code,
editing project files), notes, plans, READMEs and findings are normal `.md` files in that project,
where the user's workflow expects them; no floating window interrupts the user's flow. If unsure:
a task about a project gets a normal file; a question or a task whose deliverable is something to
read gets a scroll.

# Common failures

## Session and display

- **Black screen, the session keeps restarting.** os-session restarts the compositor when it exits.
  Two fast crashes (under 10 s) switch to software rendering (`render-mode` says `software`; the
  next login tries the GPU again); four more and it gives up and prints the log path on the
  terminal. Look in os-shell.log for `exited rc=` and the lines before it, and `coredumpctl list`.
  `os-session gpu` prints the GPU decision without starting anything (hybrid laptops: the panel GPU
  renders, the discrete one sleeps).
- **The shell (top bar, Island, tiles) vanished or flickers back.** os-shell-start restarts os-shell
  a second after it exits (`os-shell exited rc=N, restarting` in os-shell.log). A crash loop is a bug:
  collect the panic message and the core dump for a report.
- **The light field is gone or frozen.** os-backdrop-start restarts it; six starts within a minute
  switch it to the still tier (drawn once on the CPU). See os-backdrop.log.
- **A red Hyprland error banner.** `hyprctl configerrors` names the file and line. It is almost
  always a user file: `~/.config/hypr/user.lua`, `~/.config/os/display.lua` or `input.lua`. Fix the
  line (or move the file to the attic with `discard`), then `hyprctl reload` with the user's OK.
- **Shortcuts reset to the defaults.** `~/.config/os/keybinds.json` is not valid JSON
  (os-shell.log: `os: ~/.config/os/keybinds.json is not valid JSON`). Show the user, then fix it
  through `shortcuts` / `shortcut_set` (reset: `{"reset": "all"}`).
- **Wrong resolution or a monitor missing.** Settings > Display rewrites display.lua; `hyprctl -j
  monitors` shows what Hyprland sees.
- **Hyprland itself misbehaves.** Its debug log is off (it grows about 2 MB a minute and records
  window titles). With the user's OK add `hl.config({ debug = { disable_logs = false } })` to
  `~/.config/hypr/user.lua`, reload, reproduce, read
  `$XDG_RUNTIME_DIR/hypr/<instance>/hyprland.log`, then remove the line again.

## Agent

- **"failed to start agent".** The harness in `agent_cmd` is not installed or not on PATH
  (`~/.npm-global/bin`). Settings > Agent shows what is installed; `os-ctl connect` reconnects.
- **OFFLINE: QUOTA / BALANCE / KEY in the top bar.** Every enabled provider refused. The bar's agent
  dropdown lists each one and why; providers cool down and come back by themselves. Fixes: another
  model or a key in Settings > Agent, or RETRY later. A silent turn: OpenCode's log
  (`~/.local/share/opencode/log/`, `level=ERROR`) holds the refusal.
- **Background work does nothing.** Background, system and composer turns are free-only by
  default: with no free model left they are skipped. That is by design; see the `os-system` skill's
  reference/agent.md.
- **A skill is missing in the `$` picker or the harness.** OS skills are `/etc/os/skills/<name>/SKILL.md`;
  the user's are `~/.config/os/skills/`. Each needs frontmatter with `name` (lowercase, dashes, the
  folder's name) and `description`. Claude Code, Codex and Antigravity see them through links that
  os-session makes at login in `~/.claude/skills`, `~/.agents/skills` and `~/.gemini/config/skills`;
  a user's own skill of the same name wins and is left alone.

## Tiles

- **A tile shows no data.** render_ui probes the source once: `SOURCE FAILED <why>` (unreachable URL,
  a command's exit code) or `UNBOUND {{path}}` (the JSON has no such path; the line names the keys it
  has). Fix with `tile_patch` on `/source` or the binding. URLs refresh every 30 s at the fastest,
  commands and media every second, only while the tile is on screen. A `${NAME}` that is not set
  in secrets.env expands to nothing, so the API refuses: ask the user to add the key in Settings > Agent.
- **A tile looks wrong or was refused.** The result's `FIXED` and `LINT` lines say what the checks
  changed or want; refusals name the element. See the `os-tiles` skill. Bad edit: `history` then
  `revert`.
- **A tile vanished.** `list_attic` (removed tiles stay 7 days), `restore` or `restore_batch`;
  `desktop_revert` for a whole desktop change.

## Look, automations, workspaces, capture

- **Theme change not visible.** `os-theme set` printed `system=failed`: read `~/.local/state/os/theme.log`
  (system targets go through passwordless sudo; GRUB changes show at the next boot). GTK, Qt and
  Firefox apps pick changes up when restarted. Exit 2 is a validation error (an unknown key, a value
  out of range, a font that is not installed: `fc-list : family`).
- **An automation did not fire.** `rule_list` (enabled? last result?), `rule_test {id}` (next run,
  whether the conditions hold now). Agent actions are saved off until the user turns them on, and
  run at most every 30 minutes.
- **A workspace does not compose or launch.** `~/.local/state/os/workspaces/daemon.log`; in a
  terminal `os-ws --json status` (definition errors, confirmation, budget). Apps and URLs need the
  user's confirmation in Settings > Workspaces.
- **Screenshot or recording fails.** Nothing is captured while the screen is locked; a recording
  needs 1 GiB free and a recorder (`os-snap --rec-engine` names it: gpu-screen-recorder, else
  wf-recorder; a gpu-screen-recorder that cannot start falls back to wf-recorder); the reason shows in
  the Island, details in `$XDG_RUNTIME_DIR/os/recorder.log`. Reading text in a shot needs tesseract,
  finding codes needs zbar (os-snap says so in its panel).

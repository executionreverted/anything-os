# Handoff

Where the LLM-first OS stands and what comes next. The repo is the source of truth:
private GitHub `executionreverted/llm-first-os`, branch `main` (every item below is committed and pushed).

## How work runs

- **Roles:** Claude thinks, reviews, designs features and writes task briefs; implementation goes to
  OpenCode + `opencode/deepseek-v4.1-flash-free` via `tools/ds-run.ps1 -Name <task> -PromptFile .ds/<task>.md`
  (log in `.ds/<task>.log`, gitignored). Claude reviews the diff, builds, deploys, verifies, commits.
  Opus subagents only when DeepSeek can't (or, once, when its free quota ran out on 2026-12-03).
- **Build (WSL `archlinux`, user `cnr`):** `image/build-shell-linux.sh [crate...]` → `/home/cnr/os-proto/target-linux`.
  PowerShell mangles inline quotes: run `.sh` files with LF endings.
- **Dev VM:** Hyper-V `os-dev`, `172.26.240.248`, user `cnr`, key `%USERPROFILE%\.ssh\os_dev`.
  - `image/dev.ps1 deploy <ip>` builds everything, copies binaries + hyprland.lua, restarts the shell.
  - `image/dev.ps1 run <ip> <script>` runs a script from `image/` on the VM.
  - `image/remote-install-app.sh <app>` installs one app from `/tmp/<app>.new` without restarting the shell.
- **Cleanup:** `image/cleanup.sh` (or `dev.ps1 clean x`) removes stale task target dirs, old Windows builds and
  old images; packaging runs it. The WSL disk file only shrinks after a compaction (needs `wsl --shutdown`, owner's call).
- **House rules:** English code/comments; UI strings i18n (en/tr, Turkish-aware uppercase); no version numbers,
  "v2" labels or compat shims; no dead code; idle = no frames; red only per the red ledger (`docs/design.md` §0.1);
  agent tiles that change must self-update (sources/bindings), chores in one tool call.
- **VM etiquette:** the owner uses the VM at the same time. Test agents must not inject keys/clicks or restart the
  shell while the owner is active; use isolated instances (fake HOME, own window class, `/tmp` binaries) and inbox commands.

## What exists (all in the VM)

- **Image:** Arch + Hyprland 0.57 (Lua config), our GPUI shell, apps, theme layer, GPU detection (none/single/hybrid/
  NVIDIA), `os-power`, pipewire, bluez, fuzzel, playerctl, CJK/emoji fonts, timestamped images (`package-image.sh`).
- **Shell (`proto/os-shell`):** bento desktop of agent tiles (live sources, focus view sized to content, context
  menus, edit mode drag/resize, attic, inverse tiles, crop marks, print-in), dock with keycaps and the orb (state
  gestures), caption trail that fades upward with a light pool and **shredding** lines, the **composer**
  (multi-line os-ui TextInput, `@` tiles/files/folders, `$` skills from OS/Claude/OpenCode/Codex folders, chips,
  file drops, `/attach`), session approvals (Enter / S / A / Esc, Settings policy), Agents key in the dock.
- **Apps:** `os-term` (alacritty_terminal), `os-files` (panel slides from the right, ADD TO ORB), `os-settings`
  (language, display, sound devices, network/Wi-Fi, Bluetooth, agent + approvals + keys, data, about),
  `os-agents` (live agents, sessions across harnesses, reader, chat with the OS agent), `os-ws` (intent workspaces
  phase 1), all with window controls (minimize = `special:minimized`, `os-ctl minimize|restore <class>`).
- **Launcher:** Super+Space opens fuzzel (themed); the orb's input is Super+A.
- **Agent tools (`proto/os-mcp`):** render_ui (spec/detail/source/menu/tone; Image color/bindable src; Button `run`
  allowlist; media source), bulk chores (select, retire, restore_batch, edit_many, render_many, append_item), decks,
  history/snapshots, preview via os-proof, OS tools (windows, reminders, clipboard, screen, notify), theme, attic.
- **Foundations:** `os-ui` (tokens, springs, dot-matrix incl. Turkish letters, chrome, text input), `os-genui`
  (26-component catalog), `os-backdrop` (light field renderer, not yet launched by the session), `os-sound`
  (procedural UI sounds, not yet wired), `os-proof` (headless proofs, PDF).

## Next, in order (simple → complex)

1. **Symmetric dock + catalog key + window shelf** — brief ready: `docs/tasks/dock-shelf.md` (DeepSeek).
2. **Small fixes:** caret drawn over the placeholder's first letter (os-ui input); composer messages starting with
   `/` are run as shell slash commands (decide: send as text); secrets.env reload when the agent restarts;
   older OS sessions should show under "OS" in Agents (shell should record every session id it opens);
   strip the shell's UI-only GPU env when it launches apps (`prime-run` must keep NVIDIA).
3. **Top bar modules** with morphing dropdowns: Wi-Fi, sound, battery (`$XDG_RUNTIME_DIR/os/power`), weather,
   agent state and usage. Remove nothing else; built in, Omarchy/waybar as reference only.
4. **Live time bindings** (`{{now...}}`) and reject static time strings in render_ui; heartbeat converts static tiles.
5. **Geist font** (waiting for the owner's OK to download Vercel's release zip into the image).
6. **Design part 2** (`docs/design.md` §10): the Island (dock/input/caption/tray/menus as one morphing body), glass
   surfaces, launching os-backdrop under the desktop, wiring os-sound, decks/presentation mode, battery mode,
   stability (tile error isolation, dock in its own process, IO off the UI thread, bound-spec cache).
7. **Workspaces phase 1 → shell** (`docs/workspaces.md` §18.6–18.7), then phases 2–3 (habits, browser control).
8. **Later:** onboarding / first boot, Jev integration (needs API docs + `JEV_API_KEY`), real laptop test from USB,
   WSL disk compaction.

## Open items for the owner

- DeepSeek free quota was exhausted on 2026-12-03 (retried until 12:45); choose: wait, paid `opencode/deepseek-v4.1-flash`, or another free model.
- Geist font download approval.
- Verify by hand (can't be injected in the VM): drag-and-drop onto the orb, mouse hover/press details, the
  permission keys line, real audio/Bluetooth/Wi-Fi actions, NVIDIA/hybrid laptops.

# Files: what belongs to the system, what belongs to the user

## Root-owned (read-only, never edit)

| Path | What |
|---|---|
| `/etc/os/hypr/hyprland.lua` | Hyprland config (Lua). Loads, in order: theme files, `~/.config/os/display.lua`, `~/.config/os/input.lua`, `binds.lua`, `/etc/os/workspaces/os-slots.lua`, then `~/.config/hypr/user.lua` last |
| `/etc/os/hypr/binds.lua` | every system shortcut, one action per row (`id = "group.name"`); applies `~/.config/os/keybinds.json` |
| `/etc/os/theme/theme.toml`, `/etc/os/theme/AGENT.md` | the shipped look and its reference |
| `/etc/os/workspaces/*.toml`, `apps.toml`, `os-slots.lua` | default workspaces, the launch allowlist, the Hyprland side of workspaces |
| `/etc/os/opencode.json` | the OS agent's OpenCode config (model, permissions, skill paths); `OPENCODE_CONFIG` points at it |
| `/etc/os/agent-policy` (`sudo`, `approvals`, `agent_cmd`) | root-owned; Settings writes it through `os-agent-policy` (pkexec). The agent cannot change it |
| `/etc/os/providers.json` | the default model list (used until the user saves their own) |
| `/etc/os/skills/` | these skills |
| `/usr/bin/os-*` | os-session, os-shell-start, os-shell, os-mcp, os-ctl, os-theme, os-ws, os-health, os-backdrop(-start), os-lock, os-power, os-icons, os-proof, os-stt (on-device dictation), the apps (os-term, os-files, os-settings, os-agents) |

## User-owned (`~/.config/os/`)

"Tool" means: change it through the named tool or app, not by hand. Files the OS agent's harness
refuses to edit are marked "denied".

| File | Written by | Hand-editable |
|---|---|---|
| `theme.toml` | `os-theme set` / `theme` tool | no |
| `themes/<name>/theme.toml` (colour themes: an override of a shipped one, or a new one with `extends`; shipped ones in `/usr/share/os/themes`) | the user, you, Settings > Appearance > New theme from current | yes: format in `/etc/os/theme/AGENT.md` "Colour themes" |
| `settings.json` (`theme` paper/graphite/signal or a theme folder's name, `look` auto/full/lean, `reduce_motion`, `lang` en/tr, `ui_sounds`, `clipboard_history`, `agent_memory` ...) | Settings | no (denied) |
| `keybinds.json` (`{"binds": {"<id>": ["MODS + KEY"] or "none"}, "custom": [...]}`) | Settings > Keyboard shortcuts, `shortcut_set` | no: use the tool |
| `workspaces/<name>.toml` | Settings > Workspaces; the agent only proposes (`workspace_update`, `workspace_create`) | no (denied) |
| `rules/<id>.json`, `automations.json` (`daily_agent_runs`) | rule tools, Settings > Automations | no: use the rule tools |
| `settings.d/<id>.toml` (Settings > Installed sections; system ones in `/etc/os/settings.d`) | `settings_section_add`, `settings_section_list`, `settings_section_remove`; the user enables each in Settings | no: use the tools |
| `agent.json` (`heartbeat_secs`, model preferences) | Settings > Agent, the orb | no (denied) |
| `providers.json` (`chain`, `tasks`, `local_url`) | Settings > Agent | no |
| `secrets.env` (API keys, mode 600) | Settings > Agent | never read it |
| `display.lua` (`hl.monitor(...)` lines) | Settings > Display, onboarding | yes, carefully |
| `input.lua` (one `hl.config({ input = ... })`) | Settings > Input | yes, carefully |
| `skills/<name>/SKILL.md` | the user | yes: their own skills |
| `~/.config/hypr/user.lua` | the user | yes: personal Hyprland additions, loaded last so it wins |

Settings applies its own changes live. After a hand edit of a `.lua` file, `hyprctl reload` applies
it (it re-reads the whole session config: tell the user first), then `hyprctl configerrors` must
print nothing.

## Data and state (use the tools)

| Path | What | Through |
|---|---|---|
| `~/artifacts/<id>/` | a tile or deck: `view.json`, `state.json` (what the user ticked or typed), `assets/` | tile tools, never by hand |
| `~/.local/share/os/memory/memories.jsonl` | the agent's memory | memory tools (denied to edit) |
| `~/.local/share/os/whisper/ggml-*.bin` | dictation's speech models (Settings > Sound downloads them) | no |
| `~/.local/state/os/rules/` | rule run state and history | `rule_list`, `rule_test` |
| `~/.local/state/os/workspaces/` | workspace state, `daemon.log`, `layout.txt` | `workspace_*` tools |
| `~/.local/state/os/day-notes.json` | notes on calendar days | `day_note` |
| `~/.local/state/os-shell/` | the shell's inbox, session, provider cool-downs, reminders | os-ctl, `remind` |
| `~/attic/` | discarded files, tiles, themes (7 days) | `discard`, `list_attic`, `restore` |
| `~/.local/state/os-shell.log`, `os-backdrop.log`, `os/theme.log` | logs | the `os-diagnose` skill |

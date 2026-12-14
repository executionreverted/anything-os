# Anything OS

**You say what you want, and the desktop builds itself.**

Anything OS is a desktop OS concept where an AI agent is part of the system, not a chat window on
top. Instead of hunting for apps and settings, you write (or say) what you need. The agent builds the
workspace, the tile, the reminder or the fix, on a desktop that stays fast, quiet and fully yours.

▶ **[Watch the showcase video (3 min)](https://github.com/executionreverted/anything-os/releases/download/showcase/anything-os-showcase.mp4)**

![Home: live tiles for the clock, calendar, a launch board, a checklist and a note](.github/assets/home.png)

> **Status: early and experimental.** It is the author's daily driver, but expect rough edges. Run
> it from the bootable image or in a VM. The package for an existing Arch install is experimental.

## What it does

- **Workspaces from one sentence.** "Build me a board that pulls Istanbul weather and the news every
  30 minutes." The agent asks a couple of short questions with its guesses as defaults, then proposes
  a workspace. Its live tiles appear once you accept it.
- **Live tiles instead of apps you have to open.** Calendar, kanban boards, checklists, notes,
  weather, system stats and more. You edit them in place, drag them between workspaces, and Ctrl+Z
  undoes anything, even a tile thrown onto another workspace.
- **An agent that works where you work.** It runs your tests, edits the file, runs them again, and
  it notices a red test on its own. It asks first before anything sensitive, such as looking at your
  screen or running a risky command.
- **Reminders and day notes in plain words.** "Meeting with Ahmet tomorrow at six, remind me" lands
  on the calendar tile. With a calendar account connected, it syncs both ways.
- **Its own apps:** terminal, files, a video cutter, a local model manager, a disk map, a system
  monitor, a document viewer and a shared file picker.
- **One look, everywhere.** Changing the theme recolours the shell, every app and even Neovim, live.
- **Dictation, a morning brief, agent memory, automations,** and an English or Turkish UI. The agent
  answers in your UI language.
- **No login needed to start.** It works out of the box on a free model. Add your own API key (any
  OpenCode provider), or run local models through Ollama.

![The agent fixed the failing discount test: the corrected line in Neovim beside the test run](.github/assets/agent.png)

## How it is built

| Layer | What |
|---|---|
| Base | Arch Linux |
| Compositor | Hyprland 0.57+, configured in its Lua format (`image/rootfs/etc/os/hypr/`) |
| Shell and apps | Rust with [GPUI](https://www.gpui.rs/) (Zed's GPU UI framework): `proto/os-*` |
| Agent | [OpenCode](https://opencode.ai) over ACP. The default model is free and needs no account |
| Agent tools | `os-mcp`, an MCP server for tiles, workspaces, calendar, reminders, notes, memory, files, the shell and the screen |
| Agent skills | `image/rootfs/etc/os/skills/`, linked into Claude Code, Codex and OpenCode |
| Workspaces | `os-ws`, intent workspaces that the agent composes and you confirm |

Everything installs under `/usr` (`proto/prefix.rs`). User state lives in `~/.config/os` and
`~/.local/state/os`.

## Try it

**Bootable image (recommended).** `image/build-image.sh` builds a USB/VM image with everything set
up. Its OSDROP partition shows up on Windows with logs and the showcase kit.

**On an existing Arch Linux install (experimental).** Follow [AGENTS.md](AGENTS.md). It is written
so a coding agent can do the install for you: it backs up everything first, installs only what the
OS needs, adds an "OS (experimental)" login session, and explains how to uninstall and restore. In
short:

```sh
git clone https://github.com/executionreverted/anything-os.git ~/src/anything-os
cd ~/src/anything-os/packaging/arch && makepkg -si
```

**Without touching your system.** The showcase video was recorded in an Arch container on an Omarchy
laptop: the package built inside the container, and Hyprland ran nested on a headless 1920x1080
output. `tools/showcase/` has the demo kit (`prep.sh`, `record.sh` and the shooting script).

## Repository map

```
proto/        Rust crates: os-shell (bar, dock, desktop, agent UI), os-mcp, os-ws, apps (os-term,
              os-files, os-cut, os-models, os-disk, os-monitor, ...), os-ui (shared widgets)
image/        image build scripts and image/rootfs (configs, session scripts, skills, themes)
packaging/    the Arch package (os-desktop) for existing systems
tools/        the showcase kit
```

## Contributing

Issues and pull requests are welcome. The code, comments and UI strings are in English. The UI
also ships in Turkish (`proto/os-shell/src/i18n.rs`). Please keep changes small and focused.

## License

[MIT](LICENSE). The Geist fonts are OFL-1.1, and bundled third-party parts keep their own licences.

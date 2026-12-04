---
name: os-diagnose
description: Diagnoses problems on this OS. Use when something is broken, slow, missing or acting strangely (black or frozen screen, the shell or top bar restarting, the agent offline or refusing, a tile not updating, shortcuts not working, a Hyprland config error banner, a theme change not applied, automations not firing, workspaces not composing, screenshots or recordings failing) or when the user asks for logs or a bug report.
---

# Diagnose

Work from evidence: read the logs and the state, name the cause, fix the smallest thing, check the
fix. Never restart the session, kill the shell, reboot or reload Hyprland without asking. Never print
`~/.config/os/secrets.env`, `env` or a process environment while you look (rule 6 of the `os-system`
skill); redact tokens and personal data from anything you quote.

## First look (read-only)

1. `health` tool, or `os-health` in a shell: one JSON with the session (is os-shell running, render
   mode, the last 30 log lines), failed systemd units, GPU and Vulkan, network, root disk.
2. The log of the part that misbehaves (table below). Read the end of it, then search for `error`,
   `warn`, `panic`, `exited rc=`.
3. `hyprctl configerrors` (empty = Hyprland's config is fine), `hyprctl -j clients` / `monitors`.
4. Crashes: `coredumpctl list os-shell` (or os-backdrop, Hyprland), then `coredumpctl info <PID>`
   for the backtrace's first frames.

In the shell's agent, open logs with the file read tool: its bash rules refuse commands that name
`~/.local/state/os*`.

| Part | Log or state |
|---|---|
| Session, compositor, shell (Hyprland's own output lands here too) | `~/.local/state/os-shell.log` (trimmed past 5 MB) |
| Render mode (`gpu` or `software` after repeated crashes) | `~/.local/state/render-mode`; tier: `$XDG_RUNTIME_DIR/os/gfx-tier` |
| Light field behind the desktop | `~/.local/state/os-backdrop.log` |
| System theme (sudo targets, icons) | `~/.local/state/os/theme.log` |
| Workspaces daemon | `~/.local/state/os/workspaces/daemon.log`; terminal: `os-ws --json status` |
| Automations | `rule_list` (last run and result), `rule_test {id}`; `~/.local/state/os/rules/history/<id>.jsonl` |
| Provider cool-downs | Settings > Agent; `~/.local/state/os-shell/providers.json` |
| OpenCode | `~/.local/share/opencode/log/` |
| Screen recording | `$XDG_RUNTIME_DIR/os/recorder.log` |
| Hyprland debug log | off by default; see [reference/failures.md](reference/failures.md) |

## Common failures

Symptoms, causes and fixes: [reference/failures.md](reference/failures.md).

## Reporting

When you cannot fix it, or the user wants a report, write one with `save` to
`~/Documents/os-report-<date>.md`: what happened and when, the steps to reproduce, the `health`
JSON, the relevant log lines (at most 50, secrets and personal data removed), `hyprctl version`,
`hyprctl configerrors`, the harness and its version (`opencode --version`), and what you already
tried. Tell the user where it is in one line.

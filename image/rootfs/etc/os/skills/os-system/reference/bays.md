# Bays

A bay is an isolated, disposable copy of a git repo for one coding task. Use one for risky or
parallel work: a refactor, an experiment, a dependency upgrade, several agents on one repo. Do not
use one for a small fix the user asked to make in place.

- **Made in an instant.** A btrfs snapshot when the repo is its own subvolume, otherwise a reflink
  copy into a new subvolume, otherwise a plain copy (with a warning). The copy already holds
  `node_modules`, `target/` and `.env`. It is a full repo with its own branch `bay/<name>` and HEAD
  (not a git worktree).
- **Where:** `~/.local/share/os/bays/<name>/tree`, with `meta.json` beside it (origin, base commit,
  backend, harness, status).
- **Processes:** `os-bay run <name> -- <cmd>` starts the command in a systemd user scope of the
  bay's slice (lower CPU and disk weight, a soft memory cap) and, when bubblewrap is installed, a
  mount namespace: the tree and the harnesses' config folders are writable, the rest of `$HOME` is
  read-only (writes there are thrown away), other bays and the origin repo are hidden, and so are
  `~/.ssh`, `~/.gnupg`, cloud credentials and `secrets.env`. The network stays open for now. A
  namespace is not a VM: it stops mistakes, not a determined attacker.
- **Disk:** creating refuses below 2 GB free; `status` warns when a bay holds more than 1 GB of its
  own data. The OS may boot from a USB stick: land or discard bays when done.

## Verbs

| Do | os-mcp tool | Command |
|---|---|---|
| Make one | `bay_create` {repo, name?, intent?} | `os-bay create <repo> [--name N]` |
| See them | `bay_list`, `bay_status` {name} | `os-bay list`, `os-bay status <name>` |
| The change | `bay_diff` {name} | `os-bay diff <name>` |
| Hand it back | `bay_land` {name, how: branch or patch} | `os-bay land <name> [--patch [FILE or -]]` |
| Pause | | `os-bay freeze <name>`, `os-bay thaw <name>` |
| Delete for good | `bay_discard` {name} (asks) | `os-bay discard <name>` (asks unless `--yes`) |
| Old idle bays | | `os-bay prune [--days N]` (lists them, deletes nothing) |

Landing never merges: `branch` fetches the work (commits plus uncommitted edits as one commit on
top) into the origin repo as branch `bay/<name>` without touching its checkout; `patch` writes a
patch (`git apply --index` takes it). Tell the user where it is and how to review it. Discard only
with the user's yes, never for a bay another agent is working in. The Agents app (Live) lists the
bays with keys for a terminal in the bay, its diff, land and discard.

## Claude Code

Claude Code's `WorktreeCreate` and `WorktreeRemove` hooks make its own worktrees bays: `claude
--worktree`, the `EnterWorktree` tool and subagents with `isolation: "worktree"` then get a bay.
The user wires it in their own Claude Code settings (never edit `~/.claude` for them); print the
snippet with `os-bay hook claude-settings`:

```json
{
  "hooks": {
    "WorktreeCreate": [{ "hooks": [{ "type": "command", "command": "os-bay hook claude-create" }] }],
    "WorktreeRemove": [{ "hooks": [{ "type": "command", "command": "os-bay hook claude-remove" }] }]
  }
}
```

- Create: the bay is named `cc-<worktree name>`; the hook prints the tree path, which Claude Code
  uses as the session's folder. `.worktreeinclude` is not needed: the snapshot holds everything.
- Remove: a bay with nothing changed since it was made is discarded; one with changes (or running
  processes) is kept and marked closed, for the user to land or discard. A path that is not a bay is
  refused. Subagent worktrees are never removed by Claude Code: they stay as bays until discarded.
- The Claude Code session itself is not inside the bay's scope or sandbox (Claude Code runs it);
  start Claude in a bay with `os-bay run <name> -- claude` for that.

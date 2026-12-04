# The agent: harness, models, providers

- Harness: `agent_cmd` in the root-owned `/etc/os/agent-policy` (default `opencode acp`; also
  `claude-code-acp`, `codex-acp`), chosen in Settings > Agent. The shell starts it with the os-mcp
  server attached and its own empty folder `~/.local/share/os/agent-cwd` as the working folder (use
  absolute or `~/` paths for the user's files). OpenCode reads `/etc/os/opencode.json`
  (`OPENCODE_CONFIG`, set by os-session): the default model, the permission rules (what asks, what is
  denied) and the skill folders. Project config in the working folder is off.
- API keys: `~/.config/os/secrets.env` (mode 600), set in Settings > Agent, sourced at login. Never
  read or print it; to check a key exists, ask the user or look at Settings.
- Approvals: `approvals` in `/etc/os/agent-policy`, `ask` | `session` | `all` (Settings >
  Permissions). Commands with sudo, doas, pkexec, su, run0 or systemd-run always ask.
- Administrator rights: `sudo=on|off` in `/etc/os/agent-policy` (Settings > Permissions, off by
  default). Off: the agent runs with no_new_privs, so sudo, pkexec and every setuid program fail for
  it. Do not try to work around that; tell the user what needs root and let them run it or turn the
  setting on. Only root writes the policy file; never try to change it.

## Models by task, free first

`~/.config/os/providers.json` (else `/etc/os/providers.json`), edited in Settings > Agent:

```json
{ "chain": [ { "model": "opencode/deepseek-v4.1-flash-free", "on": true, "free": true },
             { "model": "opencode-go/deepseek-v4.1-flash", "on": true, "free": false } ],
  "local_url": "http://localhost:11434/v1",
  "tasks": { "chat": { "model": null, "free_only": false },
             "system": { "model": null, "free_only": true },
             "background": { "model": null, "free_only": true },
             "composer": { "model": null, "free_only": true } } }
```

- `chain`: the enabled models in order ("provider/model" as the harness names them). When a provider
  refuses (quota, rate limit, balance, key, server error) it cools down (until the reset it names,
  else an hour; 5 minutes after a server error) and the turn moves to the next model; cool-downs
  survive restarts (`~/.local/state/os-shell/providers.json`) and Settings shows them.
- Free: a model marked `"free": true`, a local one, or an id ending in `-free` / `:free`.
- `tasks`: per kind of turn (chat = the user's messages, system = the shell's own messages,
  background = heartbeat and new-day review, composer = workspace composing, automation = rule
  prompts) a model of its own or the chain, and `free_only`. Background work stays on free models
  unless the user says otherwise. A local OpenAI-compatible endpoint (Ollama, llama.cpp) in the chain
  is declared to OpenCode as the `ollama` provider.
- The heartbeat (`heartbeat_secs`, default 600) reviews stale static tiles; the first one of a day is
  the new-day review.

Suggest changes in words and send the user to Settings > Agent; do not hand-edit providers.json or
agent.json while the shell runs.

## The Doorbell (outside coding agents)

Any coding agent on the machine can ring the shell when it finishes or waits for the user: the ring
becomes a Queue ticket (NEEDS for blocked, DONE for done or failed), the dial shows how many wait, and
↗ on the ticket focuses the agent's window. `os-bell` sends it (one line to
`$XDG_RUNTIME_DIR/os-bell.sock`; it always exits 0 and prints nothing). With `OS_BELL_OFF=1` it stays
quiet (the shell's own agent runs that way: it reports over ACP).

- Claude Code: built in. Root-owned hooks in `/etc/claude-code/managed-settings.d/50-os-bell.json`
  (UserPromptSubmit, PermissionRequest, Notification, Stop, StopFailure) run `os-bell --harness claude`;
  the user's own hooks keep working alongside them.
- Codex CLI: the user adds to `~/.codex/config.toml` (never write it for them; show the line):
  `notify = ["/usr/local/bin/os-bell", "--harness", "codex"]` (done after each turn; it is the only
  event `notify` sends). Approvals ring through os-term (below) when Codex's TUI notifications
  (`[tui] notifications`) come out as OSC 9, or through the idle guess.
- OpenCode in a terminal: opt in with
  `mkdir -p ~/.config/opencode/plugins && ln -s /etc/os/opencode/os-bell.js ~/.config/opencode/plugins/`
  (session idle and permission asks).
- Anything else in os-term: OSC 9 / OSC 777 notifications ring, and a claude, codex, aider or gemini
  in the foreground that goes quiet after a burst of output rings once per turn. Where a harness's hooks
  already report from a folder, the terminal's guesses there stay quiet.
- By hand or from scripts: `os-bell --harness <a-z0-9-> --state start|done|blocked|error
  [--title T] [--detail D] [--cwd DIR] [--session ID]`. Text is capped and shown as data.

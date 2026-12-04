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

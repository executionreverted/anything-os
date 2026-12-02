# Visual check of os-agents (read-only hub). Runs it twice: with a fake HOME holding synthetic Claude/Codex
# fixtures (plus a generated demo transcript with markdown, a tool run, notes and an API error) and links
# to the real OpenCode data and os-shell session id (EN), then with the real HOME (TR, no actions pressed).
# Starts one fake "claude" process (a renamed sleep) for the LIVE section and kills only what it started.
export XDG_RUNTIME_DIR=/run/user/1000
export WAYLAND_DISPLAY=$(cd /run/user/1000 && ls -t | grep -E '^wayland-[0-9]+$' | head -1)
export HYPRLAND_INSTANCE_SIGNATURE=$(ls -t /run/user/1000/hypr | head -1)
chmod +x /tmp/os-agents
FH=/tmp/osa-home; rm -rf "$FH" /tmp/osa-fake /tmp/osav-*.png; mkdir -p "$FH/.local/share" "$FH/.local/state/os-shell" "$FH/.config" /tmp/osa-fake/proj
tar -xf /tmp/osa-fixtures.tar -C "$FH"   # -> .claude/... and .codex/...
ln -s /home/cnr/.local/share/opencode "$FH/.local/share/opencode"
cp /home/cnr/.local/state/os-shell/session "$FH/.local/state/os-shell/session" 2>/dev/null

# Demo transcript: a prompt that starts with markup, markdown reply, a run of 5 tool calls (one failing),
# a '!' shell command with output, an API error, an interrupt and a final reply. Times are minutes ago.
python3 - "$FH" <<'PY'
import json, datetime, os, sys
home = sys.argv[1]
d = os.path.join(home, '.claude/projects/-tmp-osa-fake-proj'); os.makedirs(d, exist_ok=True)
now = datetime.datetime.now(datetime.timezone.utc)
sid = '77777777-7777-4777-8777-777777777777'
def ts(m): return (now - datetime.timedelta(minutes=m)).strftime('%Y-%m-%dT%H:%M:%S.000Z')
def base(t, m): return {"type": t, "cwd": "/tmp/osa-fake/proj", "sessionId": sid, "timestamp": ts(m), "gitBranch": "main", "isSidechain": False}
def u(c, m): return {**base("user", m), "message": {"role": "user", "content": c}}
def a(c, m, mid, **kw): return {**base("assistant", m), **kw, "message": {"id": mid, "model": "claude-opus-5-5", "content": c}}
md = ("## Cause\nThe card uses **`width: 100%`** plus a margin, so it overflows its parent.\n\n"
      "- the flex parent does not shrink it\n- the margin is added __outside__ the 100%\n\n"
      "1. Remove the margin\n2. Use `gap` on the parent\n\n"
      "```css\n.card { width: 100%; margin-right: 24px; } /* overflows: 100% + 24px is wider than the parent box, so the row scrolls sideways */\n```\n"
      "See [the sizing spec](https://www.w3.org/TR/css-sizing-3/) for the details.")
tools = [("t1", "Read", {"file_path": "/tmp/osa-fake/proj/src/card.css"}), ("t2", "Grep", {"pattern": "margin-right"}),
         ("t3", "Bash", {"command": "npm test"}), ("t4", "Edit", {"file_path": "/tmp/osa-fake/proj/src/card.css"}),
         ("t5", "Bash", {"command": "npm run build"})]
rows = [
    u('<div class="card"> why is this card misaligned on mobile?', 30),
    a([{"type": "text", "text": md}], 29, "m1"),
    a([{"type": "tool_use", "id": i, "name": n, "input": inp} for i, n, inp in tools], 28, "m2"),
    u([{"type": "tool_result", "tool_use_id": i, "content": "1 failing" if i == "t3" else "ok", "is_error": i == "t3"} for i, _, _ in tools], 27),
    u("<bash-input>git status --short</bash-input>", 20),
    u("<bash-stdout> M src/card.css</bash-stdout><bash-stderr></bash-stderr>", 20),
    a([{"type": "text", "text": "API Error: 429 rate limited. Try again later.\nrequest id abc"}], 18, "e1", isApiErrorMessage=True, error="rate_limit"),
    u("[Request interrupted by user]", 15),
    u("ok, try again and commit", 10),
    a([{"type": "text", "text": "Done. Committed as `fix(card): drop the margin`."}], 9, "m3"),
]
with open(os.path.join(d, sid + '.jsonl'), 'w') as f:
    for r in rows: f.write(json.dumps(r) + "\n")
PY

# Fake live Claude agent: comm=claude, cwd=/tmp/osa-fake/proj, registered in sessions/<pid>.json.
cp /usr/bin/sleep /tmp/osa-fake/claude
(cd /tmp/osa-fake/proj && exec /tmp/osa-fake/claude 300) & FAKE=$!
sleep 0.3
mkdir -p "$FH/.claude/sessions"; rm -f "$FH/.claude/sessions/4242.json"
echo "{\"pid\":$FAKE,\"sessionId\":\"77777777-7777-4777-8777-777777777777\",\"cwd\":\"/tmp/osa-fake/proj\",\"status\":\"busy\",\"name\":\"card\",\"kind\":\"interactive\"}" > "$FH/.claude/sessions/$FAKE.json"

raise() { hyprctl dispatch 'hl.dsp.window.alter_zorder({mode="top", window="class:os-agents"})' >/dev/null; }
k() { hyprctl dispatch "hl.dsp.send_shortcut({mods=\"$1\", key=\"$2\", window=\"class:os-agents\"})" >/dev/null; sleep ${3:-0.4}; }
geo() { hyprctl clients | awk 'BEGIN{RS=""} /class: os-agents($|[^-])/{match($0,/at: [0-9-]+,[0-9-]+/); a=substr($0,RSTART+4,RLENGTH-4); match($0,/size: [0-9]+,[0-9]+/); b=substr($0,RSTART+6,RLENGTH-6); sub(",","x",b); print a" "b; exit}'; }
shot() { raise; sleep ${2:-0.5}; grim -g "$(geo)" "/tmp/osav-$1.png"; }
start() { hyprctl dispatch "hl.dsp.exec_cmd(\"env HOME=$1 OS_LANG=$2 RUST_LOG=info /tmp/os-agents > /tmp/os-agents-$2.log 2>&1\")" >/dev/null; sleep 4; }

start "$FH" en
echo "geo: $(geo)"
shot 01-list
k "" Return 0.06; shot 02-grow-early 0
sleep 0.02; shot 03-grow-mid 0
sleep 1; shot 04-reader
k ALT 2 0.15; shot 05-copy-flash 0
k "" Down 0.03; shot 06-reselect 0
sleep 1; shot 07-reader-next
k "" Escape 0.08; shot 08-closing 0
sleep 1
for c in t a m a m; do k "" $c 0.12; done; shot 09-filter-group
k "" Right 0.1; shot 10-group-opening 0
sleep 0.8; shot 11-group-open
k "" Return; sleep 1; shot 11b-group-reader
k "" Escape 0.6; k "" Left 0.8; shot 11c-group-closed
k "" Escape; k "" Escape
k "" Tab; k "" Tab; k "" Tab; k "" Tab; sleep 0.5; shot 12-tab-os
k "" Return; sleep 1.2; shot 13-os-reader
k ALT 4 0.2; shot 14-ask-flash 0
k "" Escape 1
pkill -f '^/tmp/os-agents$'; sleep 0.5

start /home/cnr tr
shot 15-tr-list
k "" Return; sleep 1.2; shot 16-tr-reader
pkill -f '^/tmp/os-agents$'
kill $FAKE 2>/dev/null
echo "--- inbox (fake home):"; cat "$FH/.local/state/os-shell/inbox" 2>/dev/null
echo "--- logs (counts only):"; grep -v '^$' /tmp/os-agents-en.log | tail -12; grep -v '^$' /tmp/os-agents-tr.log | tail -6
ls -la /tmp/osav-*.png

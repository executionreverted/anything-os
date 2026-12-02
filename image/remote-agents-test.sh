# Visual check of os-agents (read-only hub). Runs it twice: with a fake HOME holding synthetic Claude/Codex
# fixtures plus links to the real OpenCode data and os-shell session id (EN), then with the real HOME (TR).
# Starts one fake "claude" process (a renamed sleep) for the LIVE section and kills only what it started.
export XDG_RUNTIME_DIR=/run/user/1000
export WAYLAND_DISPLAY=$(cd /run/user/1000 && ls -t | grep -E '^wayland-[0-9]+$' | head -1)
export HYPRLAND_INSTANCE_SIGNATURE=$(ls -t /run/user/1000/hypr | head -1)
chmod +x /tmp/os-agents
FH=/tmp/osa-home; rm -rf "$FH" /tmp/osa-fake /tmp/osav-*.png; mkdir -p "$FH/.local/share" "$FH/.local/state/os-shell" "$FH/.config" /tmp/osa-fake/proj
tar -xf /tmp/osa-fixtures.tar -C "$FH"   # -> .claude/... and .codex/...
ln -s /home/cnr/.local/share/opencode "$FH/.local/share/opencode"
cp /home/cnr/.local/state/os-shell/session "$FH/.local/state/os-shell/session" 2>/dev/null
# Fake live Claude agent: comm=claude, cwd=/tmp/osa-fake/proj, registered in sessions/<pid>.json.
cp /usr/bin/sleep /tmp/osa-fake/claude
(cd /tmp/osa-fake/proj && exec /tmp/osa-fake/claude 300) & FAKE=$!
sleep 0.3
mkdir -p "$FH/.claude/sessions"; rm -f "$FH/.claude/sessions/4242.json"
echo "{\"pid\":$FAKE,\"sessionId\":\"11111111-1111-4111-8111-111111111111\",\"cwd\":\"/tmp/osa-fake/proj\",\"status\":\"busy\",\"name\":\"splash\",\"kind\":\"interactive\"}" > "$FH/.claude/sessions/$FAKE.json"

raise() { hyprctl dispatch 'hl.dsp.window.alter_zorder({mode="top", window="class:os-agents"})' >/dev/null; }
k() { hyprctl dispatch "hl.dsp.send_shortcut({mods=\"$1\", key=\"$2\", window=\"class:os-agents\"})" >/dev/null; sleep ${3:-0.4}; }
geo() { hyprctl clients | awk 'BEGIN{RS=""} /class: os-agents($|[^-])/{match($0,/at: [0-9-]+,[0-9-]+/); a=substr($0,RSTART+4,RLENGTH-4); match($0,/size: [0-9]+,[0-9]+/); b=substr($0,RSTART+6,RLENGTH-6); sub(",","x",b); print a" "b; exit}'; }
shot() { raise; sleep ${2:-0.5}; grim -g "$(geo)" "/tmp/osav-$1.png"; }
start() { hyprctl dispatch "hl.dsp.exec_cmd(\"env HOME=$1 OS_LANG=$2 RUST_LOG=info /tmp/os-agents > /tmp/os-agents-$2.log 2>&1\")" >/dev/null; sleep 4; }

start "$FH" en
echo "geo: $(geo)"
shot 1-list
k "" Return 0.05; shot 2-growing 0
sleep 1; shot 3-reader
k ALT 4 0.5; shot 3b-ask 0.1
k "" Down 0.05; shot 4-morph 0
sleep 1; shot 5-reader-next
k "" Up; k "" Up; k "" Up; sleep 1; shot 6-reader-up
k "" Escape 1; k "" Tab; k "" Tab; shot 7-tab-codex
k "" Tab; k "" Tab; shot 8-tab-os
k "" Escape; for c in s p l a s h; do k "" $c 0.15; done; shot 9-filter
k "" Escape
pkill -f '^/tmp/os-agents$'; sleep 0.5

start /home/cnr tr
shot 10-tr-real
k "" Return; sleep 1; shot 11-tr-reader
pkill -f '^/tmp/os-agents$'
kill $FAKE 2>/dev/null
echo "--- inbox (fake home):"; cat "$FH/.local/state/os-shell/inbox" 2>/dev/null
echo "--- logs (counts only):"; grep -v '^$' /tmp/os-agents-en.log | tail -8; grep -v '^$' /tmp/os-agents-tr.log | tail -5
ls -la /tmp/osav-*.png

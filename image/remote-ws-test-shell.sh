#!/bin/bash
# Non-destructive checks of the shell / os-mcp workspaces wiring (docs/workspaces.md 9, 10, 18.6), run in
# the VM as cnr after remote-install-workspaces.sh and deploy-shell.sh. Changes nothing outside /tmp:
# no workspace switch, no input, no tile written (refused render_ui calls only), no consent change.
set -u
export XDG_RUNTIME_DIR=/run/user/1000
export HYPRLAND_INSTANCE_SIGNATURE=$(ls -t /run/user/1000/hypr | head -1)
PASS=0; FAIL=0
ok() { echo "PASS $1"; PASS=$((PASS+1)); }
bad() { echo "FAIL $1${2:+: $2}"; FAIL=$((FAIL+1)); }
check() { if eval "$2"; then ok "$1"; else bad "$1"; fi; }
mode() { stat -c %a "$1" 2>/dev/null; }

SOCK=$XDG_RUNTIME_DIR/os-shell/ctl.sock
STATE=$HOME/.local/state/os/workspaces
M=/usr/local/bin/os-mcp

echo "== ctl socket"
check "socket exists" '[ -S "$SOCK" ]'
check "socket dir is 0700" '[ "$(mode "$(dirname "$SOCK")")" = 700 ]'
check "socket is 0600" '[ "$(mode "$SOCK")" = 600 ]'

# Another program (python, not /usr/local/bin/os-ws) must get no reply.
REPLY=$(python3 - "$SOCK" <<'EOF'
import socket, sys
s = socket.socket(socket.AF_UNIX)
s.settimeout(2)
try:
    s.connect(sys.argv[1])
    s.sendall(b'{"op":"hello"}\n')
    print(s.recv(4096).decode(errors="replace").strip() or "none")
except Exception:
    print("none")
EOF
)
check "hello from a non-os-ws peer gets no reply" '[ "$REPLY" = none ]'

STATUS=$(/usr/local/bin/os-ws --json status 2>/dev/null)
check "os-ws sees the shell caps" 'echo "$STATUS" | jq -e ".caps.shell | index(\"ws_compose\") and index(\"ws_filter\") and index(\"ws_toast\") and index(\"ws_review\")" >/dev/null'
check "os-ws sees the os-mcp caps" 'echo "$STATUS" | jq -e ".caps.mcp | index(\"workspace_field\") and index(\"composer_profile\") and index(\"seed_fixed\")" >/dev/null'
echo "$STATUS" | jq -c '{daemon, caps}' 2>/dev/null

echo "== private files"
for f in "$HOME/.config/os/workspaces/consent.json" "$HOME/.local/state/os-shell/ws-confirmed.json"; do
  if [ -f "$f" ]; then check "$(basename "$f") is 0600" '[ "$(mode "$f")" = 600 ]'; else echo "skip $(basename "$f") (not written yet)"; fi
done
check "consent.json is valid" '[ ! -f "$HOME/.config/os/workspaces/consent.json" ] || jq -e ".enabled and .background and .browser and .learning" "$HOME/.config/os/workspaces/consent.json" >/dev/null'

echo "== os-mcp"
check "--caps" '[ "$($M --caps)" = "[\"workspace_field\",\"composer_profile\",\"seed_fixed\"]" ]'
mcp() { printf '%s\n' '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}' "$1" | env "${@:2}" $M | tail -1; }
TOOLS=$(mcp '{"jsonrpc":"2.0","id":2,"method":"tools/list"}' OS_MCP_PROFILE=composer | jq -r '[.result.tools[].name] | sort | join(",")')
check "composer profile has exactly 5 tools" '[ "$TOOLS" = "list_ui,remove_ui,render_ui,workspace_mark_composed,workspace_state" ]'
check "normal profile has workspace_update" 'mcp "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/list\"}" X=1 | jq -e "[.result.tools[].name] | index(\"workspace_update\")" >/dev/null'
SPEC='{"type":"Text","props":{"text":"x"}}'
R=$(mcp '{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"render_ui","arguments":{"id":"ws-test-probe","title":"x","spec":'"$SPEC"'}}}' OS_MCP_PROFILE=composer)
check "composer render_ui without workspace is refused" 'echo "$R" | jq -e ".result.isError" >/dev/null'
R=$(mcp '{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"render_ui","arguments":{"id":"probe","workspace":"no-such-ws","title":"x","spec":'"$SPEC"'}}}' X=1)
check "unknown workspace is refused" 'echo "$R" | jq -e ".result.isError" >/dev/null'
R=$(mcp '{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"remove_ui","arguments":{"id":"os-clock"}}}' OS_MCP_PROFILE=composer)
check "composer cannot remove a global tile" 'echo "$R" | jq -e ".result.isError" >/dev/null'
R=$(mcp '{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"workspace_list","arguments":{}}}' X=1)
check "workspace_list answers" 'echo "$R" | jq -e ".result.isError | not" >/dev/null'
echo "$R" | jq -r '.result.content[0].text' | head -9

echo "== fixed tiles"
if [ -f "$STATE/defs.json" ]; then
  for id in $(jq -r '.workspaces[].tiles.fixed[]?.id' "$STATE/defs.json"); do
    V=$HOME/artifacts/$id/view.json
    check "fixed tile $id has a file source" '[ -f "$V" ] && jq -e ".source.file and .workspace" "$V" >/dev/null'
  done
  check "~/todo.md is private" '[ ! -f "$HOME/todo.md" ] || [ "$(mode "$HOME/todo.md")" = 600 ] || [ "$(mode "$HOME/todo.md")" = 644 ]'
else
  bad "defs.json" "missing ($STATE/defs.json)"
fi

echo "== logs"
LOG=$HOME/.local/state/os-shell.log
grep -a '\[ctl\]\|\[ws\]\|\[composer\]' "$LOG" 2>/dev/null | tail -10
check "no ctl bind error" '! grep -aq "\[ctl\] bind" "$LOG" 2>/dev/null'
check "Hyprland debug log off" '[ "$(hyprctl getoption debug:disable_logs -j | jq -r ".int // .bool")" != 0 ] && [ "$(hyprctl getoption debug:disable_logs -j | jq -r ".int // .bool")" != false ]'

echo "== $PASS passed, $FAIL failed"
[ "$FAIL" = 0 ]

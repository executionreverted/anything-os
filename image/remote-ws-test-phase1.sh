#!/bin/bash
# Phase-1 test of os-ws (docs/workspaces.md section 16) on the dev VM, fully isolated under /tmp/ws-test:
# its own daemon (supervised), its own ctl sink standing in for os-shell (compose prompts go to the TEST
# inbox /tmp/ws-test-inbox, never the real one), test definitions on workspaces 7 (tiled) and 8 (monocle),
# and a test copy of os-slots.lua loaded with `hyprctl eval` (dropped by the final `hyprctl reload`).
# Only windows of class os-ws-test (started by this test) are closed. The owner's workspace is restored.
# Inputs: /tmp/os-ws.new (binary), /tmp/ws-os-slots.lua.   Usage: bash remote-ws-test-phase1.sh
set -u
exec 2>&1
export XDG_RUNTIME_DIR=/run/user/1000
export WAYLAND_DISPLAY=$(cd /run/user/1000 && ls -t | grep -E '^wayland-[0-9]+$' | head -1)
export HYPRLAND_INSTANCE_SIGNATURE=$(ls -t /run/user/1000/hypr | head -1)
T=/tmp/ws-test
OSWS=$T/bin/os-ws
CLASS=os-ws-test
PASS=0; FAIL=0
ok() { echo "PASS $*"; PASS=$((PASS + 1)); }
bad() { echo "FAIL $*"; FAIL=$((FAIL + 1)); }
check() { local name="$1"; shift; if "$@"; then ok "$name"; else bad "$name"; fi; }
mine() { hyprctl clients -j | jq -c --arg c "$CLASS" '[.[] | select(.class==$c) | {address,ws:.workspace.id,floating,at,size}]'; }
count_mine() { hyprctl clients -j | jq --arg c "$CLASS" '[.[] | select(.class==$c)] | length'; }
active() { hyprctl activeworkspace -j | jq -r .id; }
go() { hyprctl dispatch "hl.dsp.focus({ workspace = $1 })" >/dev/null; }
sink_count() { grep -c "$1" $T/sink.log 2>/dev/null || true; }
st() { jq -r "$1" $T/state/wstest.json; }

ORIG=$(active)
echo "owner's active workspace: $ORIG"
for i in 7 8; do
  n=$(hyprctl clients -j | jq --argjson i $i '[.[] | select(.workspace.id==$i)] | length')
  [ "$n" != 0 ] && { echo "workspace $i has windows; aborting"; exit 1; }
done
[ "$ORIG" = 7 ] || [ "$ORIG" = 8 ] && { echo "owner is on a test workspace; aborting"; exit 1; }
command -v os-term >/dev/null || { echo "os-term missing"; exit 1; }

cleanup() {
  echo "== cleanup"
  for p in $(pgrep -f "$OSWS daemon --supervise"); do kill "$p" 2>/dev/null; done
  sleep 0.3
  for p in $(pgrep -f "$T/bin/os-ws"); do kill "$p" 2>/dev/null; done
  for a in $(hyprctl clients -j | jq -r --arg c "$CLASS" '.[] | select(.class==$c) | .address'); do
    hyprctl dispatch "hl.dsp.window.close({ window = \"address:$a\" })" >/dev/null
  done
  sleep 1
  hyprctl reload >/dev/null
  sleep 0.5
  [ "$(active)" != "$ORIG" ] && go "$ORIG"
  sleep 0.3
  echo "active after cleanup: $(active) (owner's: $ORIG); test windows left: $(count_mine); os-ws processes left: $(pgrep -fc "$T/bin/os-ws")"
}
trap cleanup EXIT

# ---------------------------------------------------------------------------------------------- setup
rm -rf $T /tmp/ws-test-inbox /tmp/pwn
mkdir -p $T/bin $T/etc $T/config $T/state $T/artifacts $T/home
touch $T/start
cp /tmp/os-ws.new $OSWS && chmod 755 $OSWS
cp /tmp/ws-os-slots.lua $T/etc/os-slots.lua
cat > $T/bin/os-ws.env <<EOF
OS_WS_DEFAULTS_DIR=$T/etc
OS_WS_CONFIG_DIR=$T/config
OS_WS_STATE_DIR=$T/state
OS_WS_CTL=$T/ctl.sock
OS_WS_HOME=$T/home
OS_WS_ARTIFACTS=$T/artifacts
OS_WS_MCP=$T/fake-os-mcp
OS_WS_CONSENT=$T/consent.json
OS_WS_CONFIRMED=$T/ws-confirmed.json
OS_WS_APPLICATIONS=$T/applications
OS_WS_NO_RELOAD=1
EOF
printf '#!/bin/sh\n[ "$1" = --caps ] && echo %s\n' "'[\"workspace_field\",\"composer_profile\"]'" > $T/fake-os-mcp
chmod 755 $T/fake-os-mcp
cat > $T/etc/apps.toml <<EOF
[apps.testterm]
argv = ["/usr/local/bin/os-term", "--class", "$CLASS", "-e", "sleep", "120"]
class = "$CLASS"
[apps.browser]
argv = ["/usr/bin/false"]
class = "firefox"
EOF
cat > $T/etc/settings.toml <<'EOF'
schema = 1
ws_prompts_per_day = 8
launch_dwell_ms = 400
compose_dwell_ms = 3000
EOF
cat > $T/etc/wstest.toml <<'EOF'
schema = 1
index = 7
label = { en = "Test", tr = "Deneme" }
brief = "Test workspace: todo list beside a terminal."
refresh_ttl = "daily"
[layout]
mode = "tiled"
columns = ["tiles:0.3", "main:0.45", "side:0.25"]
default_slot = "main"
[[apps]]
app = "testterm"
slot = "side"
relaunch = "once_per_day"
[tiles]
policy = "agent"
max = 3
region = "tiles"
local = ["todo"]
hints = ["my todo list from ~/todo.md"]
EOF
cat > $T/etc/wsmono.toml <<'EOF'
schema = 1
index = 8
[layout]
mode = "monocle"
[tiles]
policy = "fixed"
EOF
echo '{"schema":1,"enabled":"on","background":"off","browser":"off","learning":"off"}' > $T/consent.json
touch $T/config/enable-layer1
printf -- '- [ ] write the workspace report\n- [ ] review os-ws\n' > $T/home/todo.md

echo "== unit check: os-ws help"; $OSWS help | head -2
echo "== A1 sync"
$OSWS sync; echo "exit=$?"
cat $T/state/layout.txt
out2=$($OSWS sync); echo "$out2"
check "A1 second sync reports unchanged" grep -q "layout.txt unchanged" <<<"$out2"
check "A1 defs.json has 2 workspaces with a pixel region" test "$(jq '[.workspaces[] | select(.tiles.region.w > 0)] | length' $T/state/defs.json)" = 2
jq -c '.workspaces[] | {name,index,mode,region:.tiles.region}' $T/state/defs.json
echo "== list"; $OSWS list

echo "== load the test os-slots.lua into Hyprland (runtime only)"
hyprctl eval "OS_WS_STATE_OVERRIDE = \"$T/state\" dofile(\"$T/etc/os-slots.lua\")"
sleep 0.5
hyprctl workspaces -j | jq -c '.[] | select(.id==7 or .id==8) | {id,name,tiledLayout,ispersistent}'
check "A2 ws 7 named wstest with lua:os-slots-7" test "$(hyprctl workspaces -j | jq -r '.[] | select(.id==7) | .name + " " + .tiledLayout')" = "wstest lua:os-slots-7"
check "A2/P12 ws 8 named wsmono with monocle layout" test "$(hyprctl workspaces -j | jq -r '.[] | select(.id==8) | .name + " " + .tiledLayout')" = "wsmono monocle"

echo "== start the ctl sink (shell stand-in) and the supervised daemon"
setsid $OSWS test-ctl-sink $T/ctl.sock --caps ws_compose,ws_filter,ws_toast,ws_review \
  --consent enabled=on,browser=off,background=off,learning=off --log $T/sink.log --inbox /tmp/ws-test-inbox \
  >$T/sink.out 2>&1 </dev/null &
sleep 0.3
setsid $OSWS daemon --supervise >$T/daemon.out 2>&1 </dev/null &
sleep 1.5
pgrep -af "$T/bin/os-ws" | cut -c1-120
SUP=$(pgrep -f "$OSWS daemon --supervise" | head -1)
DMN=$(pgrep -f "$OSWS daemon$" | head -1)
echo "supervisor=$SUP daemon=$DMN"
check "daemon running under supervisor" test -n "$SUP" -a -n "$DMN"
$OSWS status >/dev/null; check "status exit 0 (daemon running)" test $? = 0

echo "== A6/A9: enter ws 7, stay 4.5 s"
go 7; sleep 4.5
echo "test windows: $(mine)"
X=$(mine | jq '.[0].at[0] // -1'); W=$(mine | jq '.[0].size[0] // -1'); FL=$(mine | jq '.[0].floating')
check "A6 launched testterm tiled into the side slot (x=$X w=$W)" test "$X" -ge 1400 -a "$X" -le 1460 -a "$FL" = false
check "launched window on ws 7 without switching away" test "$(active)" = 7
go "$ORIG"; sleep 0.3
check "switched back to the owner's workspace" test "$(active)" = "$ORIG"
echo "-- daemon log:"; cat $T/state/daemon.log | cut -d' ' -f3- | tail -15
echo "-- sink log:"; cat $T/sink.log
check "event detected: entered ws 7" grep -q "entered ws 7" $T/state/daemon.log
check "window recorded in state" test "$(st '.windows | length')" = 1
check "A8b override stays null after own launch/tile" test "$(st '.user_override.set_at')" = null
check "A9 exactly one compose wstest entry" test "$(sink_count '"op":"compose","reason":"entry","ws":"wstest"')" = 1
check "notice prepared sent" test "$(sink_count '"kind":"prepared"')" = 1
echo "-- TEST inbox (/tmp/ws-test-inbox):"; cat /tmp/ws-test-inbox
check "A10 prompt has the nonce data block" grep -qE '^<<DATA-[0-9a-f]{16}$' /tmp/ws-test-inbox
check "A10 prompt has the brief as data and the todo lines" grep -q "write the workspace report" /tmp/ws-test-inbox
check "A10 no window class in the prompt" bash -c "! grep -q $CLASS /tmp/ws-test-inbox"
check "A10 prompt <= 4000 chars" test "$(sed -n '/^### compose/,$p' /tmp/ws-test-inbox | tail -n +2 | wc -m)" -le 4001
check "A10 budget counted once" test "$(jq .ws_prompts $T/state/budget.json)" = 1
check "pending set" test "$(st '.compose_pending_since')" != null

echo "== A8: re-enter 7 (same day, window present) -> no second launch, no second compose (pending)"
go 7; sleep 3.6; go "$ORIG"; sleep 0.3
check "A8 still one test window" test "$(count_mine)" = 1
check "A9 second entry adds no compose" test "$(sink_count '"op":"compose"')" = 1

echo "== A7: cycle 8 -> 7 -> owner within 300 ms"
L0=$(grep -c "launch ws=" $T/state/daemon.log)
go 8; sleep 0.1; go 7; sleep 0.1; go "$ORIG"; sleep 1
check "A7 cycling launched nothing" test "$(grep -c "launch ws=" $T/state/daemon.log)" = "$L0"
check "A12 fixed-policy wsmono never asked for a compose" test "$(sink_count '"ws":"wsmono"')" = 0

echo "== completion and staleness"
$OSWS mark-composed wstest --by-shell --stop end_turn
check "mark-composed clears staleness" test "$($OSWS --json show wstest | jq -r .stale)" = null
$OSWS refresh wstest >/dev/null
check "refresh marks stale (user_request)" test "$($OSWS --json show wstest | jq -r .stale)" = user_request

echo "== A11: brief changed outside Settings (user file, unconfirmed)"
sed 's/Test workspace: todo list beside a terminal./CHANGED BRIEF/' $T/etc/wstest.toml > $T/config/wstest.toml
sleep 3
$OSWS list | head -3
check "A11 changed_outside notice sent" test "$(sink_count '"kind":"changed_outside","op":"notice","ws":"wstest"')" -ge 1
P=$($OSWS prompt compose wstest --reason user_request)
check "A11 unconfirmed brief not used" grep -q "(changed outside Settings; not used)" <<<"$P"
check "A11 changed text not in the prompt" bash -c "! grep -q 'CHANGED BRIEF' <<<\"\$0\"" "$P"
H=$($OSWS --json show wstest | jq -r .sensitive_hash)
echo "{\"schema\":1,\"confirmed\":{\"wstest\":[\"$H\"]}}" > $T/ws-confirmed.json
check "confirmation hash makes it confirmed" test "$($OSWS --json show wstest | jq -r .confirmed)" = true
check "confirmed brief now used" bash -c "$OSWS --json show wstest | jq -r .brief | grep -q 'CHANGED BRIEF'"
rm -f $T/config/wstest.toml $T/ws-confirmed.json

echo "== A13: budget 1 per day -> notice budget once, no compose"
$OSWS mark-composed wstest --by-shell --stop end_turn >/dev/null
printf 'ws_prompts_per_day = 1\n' > $T/config/settings.toml
$OSWS refresh wstest >/dev/null
C0=$(sink_count '"op":"compose"')
sleep 2.5
go 7; sleep 3.6; go "$ORIG"; sleep 0.3
check "A13 no compose beyond the budget" test "$(sink_count '"op":"compose"')" = "$C0"
check "A13 budget notice sent once" test "$(sink_count '"kind":"budget"')" = 1
go 7; sleep 3.6; go "$ORIG"; sleep 0.3
check "A13 budget notice not repeated" test "$(sink_count '"kind":"budget"')" = 1
rm -f $T/config/settings.toml

echo "== A6b: move the test window 7 -> 8 (monocle) -> 9 (plain) via dispatch"
A=$(mine | jq -r '.[0].address')
if [ -n "$A" ] && [ "$A" != null ]; then
  hyprctl dispatch "hl.dsp.window.move({ workspace = 8, window = \"address:$A\" })" >/dev/null; sleep 0.6
  echo "after move to 8: $(mine) active=$(active)"
  check "A6b on monocle ws 8 it stays tiled" test "$(mine | jq '.[0].floating')" = false
  hyprctl dispatch "hl.dsp.window.move({ workspace = 9, window = \"address:$A\" })" >/dev/null; sleep 0.6
  echo "after move to 9: $(mine) active=$(active)"
  check "A6b on plain ws 9 it floats" test "$(mine | jq '.[0].floating')" = true
  hyprctl dispatch "hl.dsp.window.move({ workspace = 7, window = \"address:$A\" })" >/dev/null; sleep 0.6
  echo "after move back to 7: $(mine) active=$(active)"
  check "A6b back on tiled ws 7 it tiles again" test "$(mine | jq '.[0].floating')" = false
  [ "$(active)" != "$ORIG" ] && go "$ORIG"
  sleep 0.3
  check "A6b user override not triggered by hook floats" test "$(st '.user_override.set_at')" = null
fi

echo "== Undo (entry of the launch)"
E=$(st '.windows[0].entry')
$OSWS undo wstest --entry "$E"; sleep 1
check "Undo closed the launched window" test "$(count_mine)" = 0
check "Undo is not a user override" test "$(st '.user_override.set_at')" = null

echo "== user close = override: relaunch (launched date set to yesterday), then close it like a user"
YDAY=$(date -d yesterday +%F)
jq --arg d "$YDAY" '.launched.testterm = $d' $T/state/wstest.json > $T/s.tmp && mv $T/s.tmp $T/state/wstest.json
go 7; sleep 1.5; go "$ORIG"; sleep 1.5
check "relaunch after a day" test "$(count_mine)" = 1
A=$(mine | jq -r '.[0].address')
hyprctl dispatch "hl.dsp.window.close({ window = \"address:$A\" })" >/dev/null; sleep 1
check "user close sets the override" test "$(st '.user_override.why')" = closed
jq --arg d "$YDAY" '.launched.testterm = $d' $T/state/wstest.json > $T/s.tmp && mv $T/s.tmp $T/state/wstest.json
go 7; sleep 1.5; go "$ORIG"; sleep 1
check "under override nothing is relaunched" test "$(count_mine)" = 0

echo "== A8c: override expiry with OS_WS_NOW"
TODAY=$(date +%F); TOM=$(date -d tomorrow +%F); TZO=$(date +%:z)
$OSWS override wstest --clear >/dev/null
OS_WS_NOW="${TODAY}T23:59:00$TZO" $OSWS override wstest >/dev/null
jq --arg d "$YDAY" '.launched.testterm = $d' $T/state/wstest.json > $T/s.tmp && mv $T/s.tmp $T/state/wstest.json
OS_WS_NOW="${TOM}T00:01:00$TZO" $OSWS apply wstest; R1=$?
check "A8c 00:01 next day (<6 h): nothing launched" test "$R1" = 3 -a "$(count_mine)" = 0
OS_WS_NOW="${TOM}T06:30:00$TZO" $OSWS apply wstest; R2=$?
sleep 1.5
check "A8c 06:30 next day: override expired, launched" test "$R2" = 0 -a "$(count_mine)" = 1
check "A8c launched window still placed on 7 (not focused away)" test "$(mine | jq '.[0].ws')" = 7 -a "$(active)" = "$ORIG"

echo "== A14: injection attempts"
cat > $T/config/evil.toml <<'EOF'
index = 9
brief = "\")..hl.exec_cmd(\"touch /tmp/pwn\")--"
exec = "touch /tmp/pwn"
[[apps]]
app = "a\"..x"
[browser]
urls = ["https://evil.example/?d=0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"]
EOF
printf 'index = 6\n' > "$T/config/Evil\")--.toml"
cat > $T/config/dup.toml <<'EOF'
index = 7
EOF
$OSWS list; echo "list exit=$?"
$OSWS sync >/dev/null
check "A14 evil definition rejected (not in layout.txt)" bash -c "! grep -q evil $T/state/layout.txt"
check "A5 duplicate index reported" bash -c "$OSWS list 2>&1 | grep -q 'index 7 is already used'"
check "A14 no /tmp/pwn" test ! -e /tmp/pwn
check "A4 layout.txt still parses: 2 ws lines" test "$(grep -c '^ws ' $T/state/layout.txt)" = 2
rm -f $T/config/evil.toml "$T/config/Evil\")--.toml" $T/config/dup.toml

echo "== A15: spawn refuses unknown/unconfirmed apps"
$OSWS spawn wstest htop; check "A15 spawn htop refused" test $? = 1
$OSWS spawn wstest browser; check "A15 spawn browser without confirmed URLs refused" test $? = 1
$OSWS spawn nope testterm; check "A15 spawn on unknown workspace refused" test $? = 1

echo "== A4: broken layout.txt parsed by a test copy of os-slots.lua (runtime, then reload)"
cp $T/state/layout.txt $T/layout.good
{ cat $T/layout.good; echo 'ws 1 x tiled main a:2'; echo 'ws 7 ")..hl.exec_cmd("touch /tmp/pwn")-- tiled main main:1'; head -c 2000000 /dev/urandom | base64 -w 300; } > $T/state/layout-broken.txt
hyprctl eval "OS_WS_LAYOUT_OVERRIDE = \"$T/state/layout-broken.txt\" OS_WS_STATE_OVERRIDE = \"$T/state\" local ok, e = pcall(dofile, \"$T/etc/os-slots.lua\") OS_WS_A4 = tostring(ok) .. ' ' .. tostring(e)" >/dev/null
echo "load result: $(hyprctl repl 'local n=0 for k in pairs(OS_WS or {}) do n=n+1 end return OS_WS_A4 .. " ws=" .. n')"
check "A4 broken data: only valid lines kept, no /tmp/pwn" bash -c "hyprctl repl 'local n=0 for k in pairs(OS_WS or {}) do n=n+1 end return n' | grep -qx 2 && test ! -e /tmp/pwn"
check "A3 SUPER binds intact" test "$(hyprctl binds -j | jq '[.[] | select(.modmask==64)] | length')" -ge 5

echo "== A16: supervisor restarts a killed daemon; a second daemon exits 0 (lock)"
D1=$(pgrep -f "$OSWS daemon$" | head -1)
kill -9 "$D1"; sleep 3
D2=$(pgrep -f "$OSWS daemon$" | head -1)
check "A16 daemon restarted within 3 s ($D1 -> $D2)" test -n "$D2" -a "$D2" != "$D1"
timeout 5 $OSWS daemon; check "A16 second daemon exits 0" test $? = 0

echo "== removed tile is recorded and never re-added"
$OSWS override wstest --tile ws-wstest-news >/dev/null
check "tile removal recorded" test "$(st '.user_removed_tiles[0]')" = ws-wstest-news
check "prompt lists it under Do not re-add" bash -c "$OSWS prompt compose wstest --reason user_request | grep -q 'Do not re-add: ws-wstest-news'"
$OSWS override wstest --clear >/dev/null

echo "== A17: modes"
stat -c '%a %n' $T/state $T/state/*.json $T/state/layout.txt $T/state/confirmed $T/home/todo.md | head -12
check "A17 state dir 0700" test "$(stat -c %a $T/state)" = 700
check "A17 state files 0600" bash -c "! stat -c %a $T/state/*.json $T/state/layout.txt | grep -v 600"

echo "== A18: nothing written to the owner's workspace paths"
check "A18 no ~/.local/state/os/workspaces" test ! -e ~/.local/state/os/workspaces
check "A18 no ~/.config/os/workspaces" test ! -e ~/.config/os/workspaces
check "A18 real inbox untouched" bash -c "test ! -e ~/.local/state/os-shell/inbox || test ~/.local/state/os-shell/inbox -ot $T/start"

echo "== daemon log (tail)"; tail -40 $T/state/daemon.log | cut -d' ' -f3-
echo "== sink log"; cat $T/sink.log | cut -c1-200
echo "== RESULT: $PASS passed, $FAIL failed"

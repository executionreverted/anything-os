#!/bin/bash
# Independent adversarial verification of os-ws phase 1 on the dev VM. Fully isolated under /tmp/ws-adv:
# own binary copy, own state/config, own ctl sink (test inbox /tmp/ws-adv/inbox), test workspaces 7 and 8,
# a test copy of os-slots.lua loaded with `hyprctl eval` (dropped by the final `hyprctl reload`).
# Closes only windows of class os-ws-adv, kills only processes under /tmp/ws-adv, restores the owner's workspace.
# Inputs: /tmp/os-ws-adv.bin, /tmp/os-slots-adv.lua
set -u
exec 2>&1
export XDG_RUNTIME_DIR=/run/user/1000
export WAYLAND_DISPLAY=$(cd /run/user/1000 && ls -t | grep -E '^wayland-[0-9]+$' | head -1)
export HYPRLAND_INSTANCE_SIGNATURE=$(ls -t /run/user/1000/hypr | head -1)
T=/tmp/ws-adv
OSWS=$T/bin/os-ws
CLASS=os-ws-adv
PASS=0; FAIL=0
ok() { echo "PASS $*"; PASS=$((PASS + 1)); }
bad() { echo "FAIL $*"; FAIL=$((FAIL + 1)); }
check() { local name="$1"; shift; if "$@"; then ok "$name"; else bad "$name"; fi; }
count_mine() { hyprctl clients -j | jq --arg c "$CLASS" '[.[] | select(.class==$c)] | length'; }
active() { hyprctl activeworkspace -j | jq -r .id; }
go() { hyprctl dispatch "hl.dsp.focus({ workspace = $1 })" >/dev/null; }
composes() { grep -c '"op":"compose"' $T/sink.log 2>/dev/null || true; }
launches() { grep -c "launch ws=" $T/state/daemon.log 2>/dev/null || true; }
dcount() { pgrep -fc "$OSWS daemon" || true; }

ORIG=$(active)
echo "owner's active workspace: $ORIG"
for i in 7 8 42; do
  n=$(hyprctl clients -j | jq --argjson i $i '[.[] | select(.workspace.id==$i)] | length')
  [ "$n" != 0 ] && { echo "workspace $i has windows; aborting"; exit 1; }
done
case "$ORIG" in 7|8|42) echo "owner on a test workspace; aborting"; exit 1;; esac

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
  rm -f /tmp/ws-adv-pwn
}
trap cleanup EXIT

rm -rf $T /tmp/ws-adv-pwn
mkdir -p $T/bin $T/etc $T/config $T/state $T/artifacts $T/home $T/out
cp /tmp/os-ws-adv.bin $OSWS && chmod 755 $OSWS
cp /tmp/os-slots-adv.lua $T/etc/os-slots.lua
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
[apps.advterm]
argv = ["/usr/local/bin/os-term", "--class", "$CLASS", "-e", "sleep", "300"]
class = "$CLASS"
[apps.browser]
argv = ["$T/bin/argv-dump"]
class = "firefox"
EOF
printf '#!/bin/sh\nprintf "%%s\\n" "$@" > %s/out/browser-argv\n' "$T" > $T/bin/argv-dump
chmod 755 $T/bin/argv-dump
cat $T/bin/argv-dump
printf 'schema = 1\nlaunch_dwell_ms = 400\ncompose_dwell_ms = 3000\n' > $T/etc/settings.toml
cat > $T/etc/advt.toml <<'EOF'
schema = 1
index = 7
brief = "adv test"
[layout]
mode = "tiled"
columns = ["tiles:0.3", "main:0.45", "side:0.25"]
default_slot = "main"
[[apps]]
app = "advterm"
slot = "side"
relaunch = "missing"
[tiles]
region = "tiles"
EOF
printf 'schema = 1\nindex = 8\nbrief = "adv mono"\n[layout]\nmode = "monocle"\n' > $T/etc/advm.toml
echo '{"schema":1,"enabled":"on","background":"off","browser":"off","learning":"off"}' > $T/consent.json
touch $T/config/enable-layer1

$OSWS sync >/dev/null; cat $T/state/layout.txt
hyprctl eval "OS_WS_STATE_OVERRIDE = \"$T/state\" dofile(\"$T/etc/os-slots.lua\")" >/dev/null
sleep 0.5
setsid $OSWS test-ctl-sink $T/ctl.sock --caps ws_compose,ws_filter --consent enabled=on,browser=off,background=off,learning=off \
  --log $T/sink.log --inbox $T/inbox >$T/sink.out 2>&1 </dev/null &
sleep 0.3
setsid $OSWS daemon --supervise >$T/daemon.out 2>&1 </dev/null &
sleep 2
check "daemon + supervisor running" test "$(dcount)" = 2

echo "== V1 rapid switching 7 <-> owner, 20 cycles at 100 ms"
for i in $(seq 1 20); do go 7; sleep 0.1; go "$ORIG"; sleep 0.1; done
sleep 4
check "V1 rapid switching launched nothing (launches=$(launches))" test "$(launches)" = 0
check "V1 rapid switching sent no compose (composes=$(composes))" test "$(composes)" = 0
check "V1 owner workspace active" test "$(active)" = "$ORIG"

echo "== V2 dwell on 7 for 4 s: one launch, one compose"
go 7; sleep 4; go "$ORIG"; sleep 0.5
check "V2 one launch" test "$(launches)" = 1
check "V2 one compose" test "$(composes)" = 1
check "V2 one test window" test "$(count_mine)" = 1

echo "== V3 alternate 7/8 with 1.5 s dwell x5 (above launch dwell, below compose dwell)"
for i in 1 2 3 4 5; do go 7; sleep 1.5; go 8; sleep 1.5; done
go "$ORIG"; sleep 0.5
check "V3 no relaunch while window present (launches=$(launches))" test "$(launches)" = 1
check "V3 no compose for 8 below dwell, no repeat for 7 (composes=$(composes))" test "$(composes)" = 1
check "V3 still one test window" test "$(count_mine)" = 1

echo "== V4 dwell on 7 then 8 repeatedly (above compose dwell)"
for i in 1 2 3; do go 7; sleep 3.5; go 8; sleep 3.5; done
go "$ORIG"; sleep 0.5
check "V4 at most one compose per workspace while pending (composes=$(composes))" test "$(composes)" = 2

echo "== V5 unknown workspace ids and special workspace"
go 42; sleep 1; go "$ORIG"; sleep 0.3
hyprctl dispatch 'hl.dsp.focus({ workspace = "name:advx" })' >/dev/null; sleep 0.7; go "$ORIG"; sleep 0.3
check "V5 daemon alive after unknown ids" test "$(dcount)" = 2
check "V5 no restart logged" bash -c "! grep -q 'restarting' $T/state/daemon.log"
check "V5 owner workspace active" test "$(active)" = "$ORIG"

echo "== V6 URL with shell metacharacters reaches the browser as one argv item (no shell)"
cat > $T/config/advu.toml <<'EOF'
schema = 1
index = 9
[browser]
urls = ["https://example.com/$(touch${IFS}/tmp/ws-adv-pwn)", "https://example.com/a;touch${IFS}/tmp/ws-adv-pwn"]
EOF
H=$($OSWS --json show advu | jq -r .sensitive_hash)
echo "{\"schema\":1,\"confirmed\":{\"advu\":[\"$H\"]}}" > $T/ws-confirmed.json
$OSWS --json show advu | jq -c '{confirmed, url_list, warnings}'
$OSWS spawn advu browser; echo "spawn exit=$?"
sleep 0.5
echo "argv seen by the browser stand-in:"; cat $T/out/browser-argv 2>&1
check "V6 no /tmp/ws-adv-pwn" test ! -e /tmp/ws-adv-pwn
rm -f $T/config/advu.toml $T/ws-confirmed.json

echo "== V7 undo with a path-traversal name (real Hyprland socket)"
$OSWS undo ../out/pwn --entry 1; echo "undo exit=$?"
ls -la $T/out
check "V7 undo refuses names outside the state folder" test ! -e $T/out/pwn.json

echo "== V8 malformed refresh_ttl in a user file while the daemon runs"
printf 'schema = 1\nindex = 6\nrefresh_ttl = "2\xc3\xbc"\n' > $T/config/typo.toml
$OSWS list >/dev/null 2>$T/list.err; echo "list exit=$?"; head -2 $T/list.err
sleep 30
echo "daemon processes after 30 s: $(dcount)"
grep -c restarting $T/state/daemon.log; tail -2 $T/state/daemon.log | cut -d' ' -f3-
check "V8 daemon survives a malformed definition" test "$(dcount)" = 2

echo "== sink log"; cut -c1-160 $T/sink.log
echo "== daemon log (tail)"; tail -25 $T/state/daemon.log | cut -d' ' -f3-
echo "== RESULT: $PASS passed, $FAIL failed"

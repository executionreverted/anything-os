# Experiment: compose a hidden named workspace from outside (Hyprland 0.57 Lua IPC), without
# switching the owner's active workspace. Only touches windows this script starts; closes them at
# the end by address. Runtime rules/layouts added through `hyprctl eval` are dropped by the final
# `hyprctl reload` (allowed). Event socket traffic is logged to /tmp/ws-events.log.
# Usage: bash remote-ws-test-compose.sh [keep|ff]   (keep: leave test windows open; ff: also test Firefox
# with a throwaway profile in /tmp, removed afterwards)
export XDG_RUNTIME_DIR=/run/user/1000
export WAYLAND_DISPLAY=$(cd /run/user/1000 && ls -t | grep -E '^wayland-[0-9]+$' | head -1)
export HYPRLAND_INSTANCE_SIGNATURE=$(ls -t /run/user/1000/hypr | head -1)
SOCK2="$XDG_RUNTIME_DIR/hypr/$HYPRLAND_INSTANCE_SIGNATURE/.socket2.sock"
WS=wstest
ACTIVE_BEFORE=$(hyprctl activeworkspace -j | jq -r .name)
echo "active before: $ACTIVE_BEFORE"
free -m | head -2

python3 -u -c "
import socket,sys
s=socket.socket(socket.AF_UNIX);s.connect('$SOCK2')
f=open('/tmp/ws-events.log','w')
while True:
  d=s.recv(65536)
  if not d: break
  f.write(d.decode(errors='replace')); f.flush()
" & LISTENER=$!
sleep 0.3

echo "== 1. register a Lua tiled layout at runtime (slot by tag os-slot-<name>)"
hyprctl eval '
hl.layout.register("os-slots", {
  recalculate = function(ctx)
    local a = ctx.area
    local slots = {
      left  = { x = a.x, y = a.y, w = a.w * 0.25, h = a.h },
      main  = { x = a.x + a.w * 0.25, y = a.y, w = a.w * 0.5, h = a.h },
      right = { x = a.x + a.w * 0.75, y = a.y, w = a.w * 0.25, h = a.h },
    }
    local free = {}
    for _, t in ipairs(ctx.targets) do
      local placed = false
      local w = t.window
      if w then
        for _, tag in ipairs(w.tags or {}) do
          local s = tag:match("^os%-slot%-(%a+)")
          if s and slots[s] then t:place(slots[s]); placed = true; break end
        end
      end
      if not placed then free[#free + 1] = t end
    end
    for i, t in ipairs(free) do t:place(ctx:grid_cell(i, #free)) end
  end,
  layout_msg = function(ctx, msg) return true end,
})'
echo "rc=$?"
echo "== 2. workspace rule for name:$WS -> layout lua:os-slots (runtime)"
hyprctl eval "hl.workspace_rule({ workspace = \"name:$WS\", layout = \"lua:os-slots\", gaps_in = 6, gaps_out = 12 })"
echo "rc=$?"
hyprctl workspacerules -j | jq -c .

echo "== 3. spawn three terminals onto the hidden workspace with exec rules (tile + slot tag)"
for slot in right left main; do
  hyprctl dispatch "hl.dsp.exec_cmd(\"os-term\", { workspace = \"name:$WS silent\", tile = true, tag = \"+os-slot-$slot\" })"
  sleep 1.5
done
sleep 2
echo "active now: $(hyprctl activeworkspace -j | jq -r .name)"
hyprctl workspaces -j | jq -c '.[] | {id,name,windows,tiledLayout}'
hyprctl clients -j | jq -c --arg ws "$WS" '.[] | select(.workspace.name==$ws) | {address,pid,class,floating,at,size,tags}'

echo "== 4. Lua query of the same workspace"
hyprctl repl "local o={} for _,w in ipairs(hl.get_workspace_windows(\"name:$WS\")) do o[#o+1]=w.address..' pid='..w.pid..' float='..tostring(w.floating)..' tags='..table.concat(w.tags,',') end return table.concat(o,' | ')"

echo "== 5. re-slot: retag left<->right with window.tag, then check whether the layout recalculated"
sel() { hyprctl clients -j | jq -r --arg ws "$WS" --arg t "$1" '.[] | select(.workspace.name==$ws and any(.tags[]; startswith($t))) | .address' | head -1; }
L=$(sel os-slot-left); R=$(sel os-slot-right); M=$(sel os-slot-main)
echo "left=$L right=$R main=$M"
if [ -z "$L" ] || [ -z "$R" ] || [ -z "$M" ]; then echo "missing windows, skipping 5-6"; else
hyprctl dispatch "hl.dsp.window.tag({ tag = \"-os-slot-left\", window = \"address:$L\" })"
hyprctl dispatch "hl.dsp.window.tag({ tag = \"+os-slot-right\", window = \"address:$L\" })"
hyprctl dispatch "hl.dsp.window.tag({ tag = \"-os-slot-right\", window = \"address:$R\" })"
hyprctl dispatch "hl.dsp.window.tag({ tag = \"+os-slot-left\", window = \"address:$R\" })"
sleep 0.5
echo "-- after retag (no recalc trigger):"
hyprctl clients -j | jq -c --arg ws "$WS" '.[] | select(.workspace.name==$ws) | {address,at,size,tags}'
hyprctl dispatch "hl.dsp.window.swap({ window = \"address:$L\", target = \"address:$R\" })"
sleep 0.5
echo "-- after swap (forces recalculate):"
hyprctl clients -j | jq -c --arg ws "$WS" '.[] | select(.workspace.name==$ws) | {address,at,size,tags}'

echo "== 6. float one window with explicit geometry on the hidden workspace (no focus change)"
hyprctl dispatch "hl.dsp.window.float({ action = \"set\", window = \"address:$M\" })"
hyprctl dispatch "hl.dsp.window.resize({ x = 600, y = 400, window = \"address:$M\" })"
hyprctl dispatch "hl.dsp.window.move({ x = 100, y = 100, window = \"address:$M\" })"
sleep 0.5
hyprctl clients -j | jq -c --arg ws "$WS" '.[] | select(.workspace.name==$ws) | {address,floating,at,size}'
echo "-- empty selector guard check: what does an empty address resolve to? (tag dispatch, harmless)"
hyprctl dispatch 'hl.dsp.window.tag({ tag = "+ws-probe-empty", window = "address:" })'
hyprctl clients -j | jq -c '.[] | select(any(.tags[]; startswith("ws-probe-empty"))) | {address,workspace:.workspace.name}'
for a in $(hyprctl clients -j | jq -r '.[] | select(any(.tags[]; startswith("ws-probe-empty"))) | .address'); do
  hyprctl dispatch "hl.dsp.window.tag({ tag = \"-ws-probe-empty\", window = \"address:$a\" })" >/dev/null; echo "removed probe tag from $a"
done
fi

if [ "$1" = ff ] && command -v firefox >/dev/null; then
  echo "== 7. firefox: exec rule matching by pid, and the remote (second launch) case"
  P=/tmp/ws-ff-test; rm -rf $P; mkdir -p $P
  hyprctl dispatch "hl.dsp.exec_cmd(\"firefox --no-remote --profile $P about:blank\", { workspace = \"name:$WS silent\", tile = true, tag = \"+os-ff-first\" })"
  for i in $(seq 1 40); do sleep 1; n=$(hyprctl clients -j | jq '[.[] | select(.class=="firefox")] | length'); [ "$n" -ge 1 ] && break; done
  echo "firefox windows after ${i}s: $n"
  hyprctl clients -j | jq -c '.[] | select(.class=="firefox") | {address,pid,ws:.workspace.name,floating,tags}'
  pgrep -a -f "profile $P" | head -3
  hyprctl dispatch "hl.dsp.exec_cmd(\"firefox --profile $P --new-window about:blank\", { workspace = \"name:$WS silent\", tile = true, tag = \"+os-ff-second\" })"
  sleep 6
  echo "-- after second (remote) launch:"
  hyprctl clients -j | jq -c '.[] | select(.class=="firefox") | {address,pid,ws:.workspace.name,floating,tags}'
fi
sleep 1
if [ "$1" != keep ]; then
  echo "== cleanup: close my windows by address"
  for a in $(hyprctl clients -j | jq -r --arg ws "$WS" '.[] | select(.workspace.name==$ws or any(.tags[]; startswith("os-ff-"))) | .address'); do
    hyprctl dispatch "hl.dsp.window.close({ window = \"address:$a\" })"
  done
  sleep 1.5
  [ "$1" = ff ] && { sleep 2; pkill -f "profile /tmp/ws-ff-test"; sleep 1; rm -rf /tmp/ws-ff-test; }
  hyprctl reload >/dev/null; echo "reloaded; rules now: $(hyprctl workspacerules -j | jq -c .)"
fi
sleep 0.5
kill $LISTENER 2>/dev/null
echo "active after: $(hyprctl activeworkspace -j | jq -r .name)"
echo "== events"
cat /tmp/ws-events.log

# Experiment: named numeric workspaces (default_name), persistent rule, Lua workspace.active hook,
# and the socket2 events emitted on a workspace switch. Briefly focuses workspace 7 and returns to
# the owner's workspace. Closes only the window it starts; runtime rules/hooks are dropped by reload.
export XDG_RUNTIME_DIR=/run/user/1000
export WAYLAND_DISPLAY=$(cd /run/user/1000 && ls -t | grep -E '^wayland-[0-9]+$' | head -1)
export HYPRLAND_INSTANCE_SIGNATURE=$(ls -t /run/user/1000/hypr | head -1)
SOCK2="$XDG_RUNTIME_DIR/hypr/$HYPRLAND_INSTANCE_SIGNATURE/.socket2.sock"
BACK=$(hyprctl activeworkspace -j | jq -r .id)
echo "active before: $BACK"
rm -f /tmp/ws-active.log /tmp/ws-events2.log
python3 -u -c "
import socket
s=socket.socket(socket.AF_UNIX);s.connect('$SOCK2')
f=open('/tmp/ws-events2.log','w')
while True:
  d=s.recv(65536)
  if not d: break
  f.write(d.decode(errors='replace')); f.flush()
" & LISTENER=$!
sleep 0.3
echo "== rules + hook (runtime)"
hyprctl eval 'hl.workspace_rule({ workspace = "7", default_name = "fun", layout = "master" })'
hyprctl eval 'hl.workspace_rule({ workspace = "8", default_name = "calm", persistent = true })'
hyprctl eval 'hl.on("workspace.active", function(ws) hl.exec_cmd("sh -c \"echo " .. tostring(ws.id) .. ":" .. ws.name .. " >> /tmp/ws-active.log\"") end)'
sleep 0.5
echo "-- workspaces after persistent rule:"; hyprctl workspaces -j | jq -c '.[] | {id,name,windows,ispersistent,tiledLayout}'
echo "== spawn a terminal on 7 silently (tagged so it can be found)"
hyprctl dispatch 'hl.dsp.exec_cmd("os-term", { workspace = "7 silent", tag = "+ws-names-test" })'
sleep 2
hyprctl workspaces -j | jq -c '.[] | {id,name,windows,tiledLayout}'
echo "== focus 7 briefly, then back to $BACK"
hyprctl dispatch 'hl.dsp.focus({ workspace = 7 })'
sleep 1
hyprctl activeworkspace -j | jq -c '{id,name,tiledLayout}'
hyprctl dispatch "hl.dsp.focus({ workspace = $BACK })"
sleep 0.5
echo "active now: $(hyprctl activeworkspace -j | jq -r .id)"
echo "== focus by name (name:fun) round-trip"
hyprctl dispatch 'hl.dsp.focus({ workspace = "name:fun" })'; sleep 0.5
echo "after name:fun -> $(hyprctl activeworkspace -j | jq -c '{id,name}')"
hyprctl dispatch "hl.dsp.focus({ workspace = $BACK })"; sleep 0.5
echo "active now: $(hyprctl activeworkspace -j | jq -r .id)"
echo "== cleanup"
for a in $(hyprctl clients -j | jq -r '.[] | select(any(.tags[]; startswith("ws-names-test"))) | .address'); do
  hyprctl dispatch "hl.dsp.window.close({ window = \"address:$a\" })"
done
sleep 1
hyprctl reload >/dev/null
sleep 0.5
echo "after reload workspaces:"; hyprctl workspaces -j | jq -c '.[] | {id,name,windows,ispersistent}'
kill $LISTENER 2>/dev/null
echo "active after: $(hyprctl activeworkspace -j | jq -r .id)"
echo "== hook log"; cat /tmp/ws-active.log 2>/dev/null
echo "== events"; cat /tmp/ws-events2.log

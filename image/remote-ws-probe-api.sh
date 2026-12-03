#!/bin/bash
# Probe (self-cleaning) of the Hyprland 0.57 Lua APIs os-ws relies on (docs/workspaces.md probes P2-P4,
# P6, P7, P9, P12) plus the raw socket protocol. Uses a free workspace id (6-9) that the owner has no
# windows on; never switches the active workspace; closes only the window it starts; runtime
# hooks/layouts/rules are dropped by the final `hyprctl reload`.
export XDG_RUNTIME_DIR=/run/user/1000
export WAYLAND_DISPLAY=$(cd /run/user/1000 && ls -t | grep -E '^wayland-[0-9]+$' | head -1)
export HYPRLAND_INSTANCE_SIGNATURE=$(ls -t /run/user/1000/hypr | head -1)
HDIR="$XDG_RUNTIME_DIR/hypr/$HYPRLAND_INSTANCE_SIGNATURE"
LOG=/tmp/ws-probe-api.log
rm -f $LOG
ACTIVE=$(hyprctl activeworkspace -j | jq -r .id)
WS=""
for i in 9 8 7 6; do
  n=$(hyprctl clients -j | jq --argjson i $i '[.[] | select(.workspace.id==$i)] | length')
  [ "$n" = 0 ] && { WS=$i; break; }
done
echo "active=$ACTIVE test ws=$WS"
[ -z "$WS" ] && { echo "no free workspace"; exit 1; }

echo "== raw socket protocol"
python3 - "$HDIR/.socket.sock" <<'EOF'
import socket, sys
def req(m):
    s = socket.socket(socket.AF_UNIX); s.connect(sys.argv[1]); s.sendall(m.encode())
    out = b""
    while True:
        d = s.recv(65536)
        if not d: break
        out += d
    return out.decode(errors="replace")
for m in ["j/activeworkspace", "j/getoption general:gaps_out", "j/getoption general.gaps_out",
          "dispatch hl.dsp.exec_cmd(\"true\")", "/dispatch hl.dsp.exec_cmd(\"true\")",
          "j/instances", "dispatch hl.dsp.nonexistent()"]:
    print(repr(m), "->", repr(req(m)[:300]))
EOF
echo "== hyprland.lock"; head -3 "$HDIR/hyprland.lock" 2>/dev/null; echo; ls -la "$HDIR"
echo "== hl.dispatch / hl.layout / hl.on types"
hyprctl repl 'return type(hl.dispatch).." "..type(hl.layout).." "..type(hl.layout and hl.layout.register).." "..type(hl.on).." "..type(hl.exec_cmd)'
hyprctl layouts

echo "== register hooks + layout at runtime"
cat > /tmp/ws-probe-hooks.lua <<EOF
local LOG = "$LOG"
local function log(s) local f = io.open(LOG, "a") if f then f:write(s .. "\n") f:close() end end
local function dump(prefix, t)
  if type(t) ~= "table" and type(t) ~= "userdata" then log(prefix .. " = " .. tostring(t) .. " (" .. type(t) .. ")") return end
  local ok, err = pcall(function()
    local o = {}
    for k, v in pairs(t) do o[#o + 1] = tostring(k) .. "=" .. (type(v) == "table" and "table" or tostring(v)) end
    table.sort(o)
    log(prefix .. ": " .. table.concat(o, " "))
  end)
  if not ok then
    log(prefix .. " not iterable (" .. type(t) .. "): " .. tostring(err))
    for _, k in ipairs({ "address", "class", "pid", "floating", "workspace", "modal", "title", "initial_class", "tags", "monitor", "id", "name" }) do
      local ok2, v = pcall(function() return t[k] end)
      log("  " .. prefix .. "." .. k .. " = " .. (ok2 and tostring(v) or ("ERR " .. tostring(v))))
    end
  end
end
PROBE_WS = $WS
hl.on("window.open", function(w)
  dump("open.arg", w)
  if w and w.workspace then dump("open.arg.workspace", w.workspace) end
  if w and w.pid then
    local f = io.open("/proc/" .. tostring(w.pid) .. "/environ", "rb")
    if f then local e = f:read("*a") f:close() log("environ has OS_WS_PROBE: " .. tostring(e:find("OS_WS_PROBE=", 1, true) ~= nil)) end
  end
  if w and w.workspace and w.workspace.id == PROBE_WS then
    local ok, err = pcall(function()
      hl.dispatch(hl.dsp.window.float({ action = "unset", window = "address:" .. tostring(w.address) }))
    end)
    log("dispatch float unset from hook: ok=" .. tostring(ok) .. " err=" .. tostring(err))
  end
end)
hl.on("window.open", function(w) log("second window.open handler ran") end)
local ok, err = pcall(hl.on, "window.move_to_workspace", function(w, ws) dump("move.arg1", w) dump("move.arg2", ws) end)
log("register window.move_to_workspace: " .. tostring(ok) .. " " .. tostring(err))
local ok2, err2 = pcall(hl.layout.register, "ws-probe", {
  recalculate = function(ctx)
    dump("ctx", ctx)
    if ctx.area then dump("ctx.area", ctx.area) end
    for i, t in ipairs(ctx.targets) do
      dump("target" .. i, t)
      if t.window then dump("target" .. i .. ".window", t.window) end
      t:place({ x = ctx.area.x + ctx.area.w * 0.75, y = ctx.area.y, w = ctx.area.w * 0.25, h = ctx.area.h })
    end
  end,
  layout_msg = function(ctx, msg) return true end,
})
log("layout.register: " .. tostring(ok2) .. " " .. tostring(err2))
local ok3, err3 = pcall(hl.layout.register, "ws-probe", { recalculate = function(ctx) end, layout_msg = function() return true end })
log("layout.register again same name: " .. tostring(ok3) .. " " .. tostring(err3))
local ok4, err4 = pcall(hl.workspace_rule, { workspace = tostring(PROBE_WS), default_name = "wsprobe", layout = "lua:ws-probe" })
log("workspace_rule: " .. tostring(ok4) .. " " .. tostring(err4))
local ok5, err5 = pcall(hl.workspace_rule, { workspace = "nonexistent-ws-probe", layout = "monocle" })
log("workspace_rule monocle: " .. tostring(ok5) .. " " .. tostring(err5))
EOF
hyprctl eval 'dofile("/tmp/ws-probe-hooks.lua")'
echo "rc=$?"
hyprctl workspacerules -j | jq -c '.[] | select(.workspaceString=="'$WS'" or .workspaceString=="nonexistent-ws-probe")'

echo "== exec os-term on $WS silently with no_initial_focus, env marker"
hyprctl dispatch "hl.dsp.exec_cmd(\"env OS_WS_PROBE=1 os-term -e sleep 40\", { workspace = \"$WS silent\", no_initial_focus = true })"
echo "rc=$?"
for i in $(seq 1 20); do sleep 0.5; n=$(hyprctl clients -j | jq --argjson i $WS '[.[] | select(.workspace.id==$i)] | length'); [ "$n" -ge 1 ] && break; done
sleep 1
hyprctl clients -j | jq -c --argjson i $WS '.[] | select(.workspace.id==$i) | {address,class,initialClass,pid,floating,at,size,ws:.workspace}'
hyprctl workspaces -j | jq -c --argjson i $WS '.[] | select(.id==$i) | {id,name,tiledLayout,windows}'
echo "active now: $(hyprctl activeworkspace -j | jq -r .id) focused: $(hyprctl activewindow -j | jq -r '.class // "none"')"
echo "== classes of all clients (P9)"; hyprctl clients -j | jq -r '.[].class' | sort | uniq -c
echo "== window rule keys (P7)"
hyprctl eval 'hl.window_rule({ name = "ws-probe-nif", match = { class = "^ws-probe-nomatch$" }, no_initial_focus = true })'; echo "no_initial_focus rule rc=$?"
hyprctl eval 'hl.window_rule({ name = "ws-probe-tile", match = { workspace = "'$WS'" }, tile = true })'; echo "workspace-match tile rule rc=$?"
hyprctl configerrors

echo "== cleanup"
for a in $(hyprctl clients -j | jq -r --argjson i $WS '.[] | select(.workspace.id==$i) | .address'); do
  hyprctl dispatch "hl.dsp.window.close({ window = \"address:$a\" })"
done
sleep 1
hyprctl reload >/dev/null
sleep 1
echo "after reload, rules: $(hyprctl workspacerules -j | jq -c 'map(.workspaceString)')"
# Does reload drop runtime hooks? Open nothing; just check the log size stays.
echo "active after: $(hyprctl activeworkspace -j | jq -r .id) (before $ACTIVE)"
echo "== hook/layout log"; cat $LOG

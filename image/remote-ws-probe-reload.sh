#!/bin/bash
# Probe P1: does a Lua layout registered at runtime survive `hyprctl reload`, can the same name be
# registered again after a reload, and do Lua globals survive? Changes only runtime state; ends with reload.
export XDG_RUNTIME_DIR=/run/user/1000
export HYPRLAND_INSTANCE_SIGNATURE=$(ls -t /run/user/1000/hypr | head -1)
hyprctl eval 'WS_PROBE_GLOBAL = 42 hl.layout.register("ws-probe-r", { recalculate = function(ctx) end, layout_msg = function() return true end })'
echo "first register rc=$?"
hyprctl repl 'return tostring(WS_PROBE_GLOBAL)'
hyprctl reload >/dev/null; sleep 1
echo "after reload global: $(hyprctl repl 'return tostring(WS_PROBE_GLOBAL)')"
hyprctl eval 'local ok, e = pcall(hl.layout.register, "ws-probe-r", { recalculate = function(ctx) end, layout_msg = function() return true end }) WS_PROBE_R = tostring(ok) .. " " .. tostring(e)'
echo "re-register after reload rc=$?"
hyprctl repl 'return WS_PROBE_R'
hyprctl configerrors
echo "== unregister api?"; hyprctl repl 'local o={} for k in pairs(hl.layout) do o[#o+1]=k end return table.concat(o," ")'
hyprctl reload >/dev/null; sleep 0.5; hyprctl configerrors

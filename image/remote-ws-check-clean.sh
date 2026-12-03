#!/bin/bash
# Read-only: confirms no os-ws test process/window is left and shows the active workspace.
export XDG_RUNTIME_DIR=/run/user/1000
export HYPRLAND_INSTANCE_SIGNATURE=$(ls -t /run/user/1000/hypr | head -1)
echo "os-ws processes: $(pgrep -fa /tmp/ws-test/bin/os-ws | wc -l)"; pgrep -fa /tmp/ws-test/bin/os-ws
echo "test windows: $(hyprctl clients -j | jq -c '[.[] | select(.class=="os-ws-test") | {address,ws:.workspace.id}]')"
echo "active: $(hyprctl activeworkspace -j | jq -c '{id,name}')"
echo "workspaces: $(hyprctl workspaces -j | jq -c 'map({id,name,windows})')"
echo "rules: $(hyprctl workspacerules -j | jq -c 'map(.workspaceString)')"
tail -3 /tmp/ws-test/state/daemon.log 2>/dev/null

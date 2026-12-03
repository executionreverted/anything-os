#!/bin/bash
# Cleans up after an interrupted remote-ws-test-phase1.sh: stops only the os-ws processes started from
# /tmp/ws-test, closes only windows of class os-ws-test, reloads Hyprland (drops the runtime test
# layouts/rules) and leaves the active workspace as it is unless it is a test workspace.
exec 2>&1
export XDG_RUNTIME_DIR=/run/user/1000
export HYPRLAND_INSTANCE_SIGNATURE=$(ls -t /run/user/1000/hypr | head -1)
for p in $(pgrep -f "/tmp/ws-test/bin/os-ws daemon --supervise"); do kill "$p"; done
sleep 0.3
for p in $(pgrep -f "/tmp/ws-test/bin/os-ws"); do kill "$p"; done
for a in $(hyprctl clients -j | jq -r '.[] | select(.class=="os-ws-test") | .address'); do
  hyprctl dispatch "hl.dsp.window.close({ window = \"address:$a\" })" >/dev/null
done
sleep 1
hyprctl reload >/dev/null
sleep 0.5
A=$(hyprctl activeworkspace -j | jq -r .id)
case "$A" in 7|8|9) hyprctl dispatch "hl.dsp.focus({ workspace = 1 })" >/dev/null;; esac
echo "left: processes=$(pgrep -fc /tmp/ws-test/bin/os-ws) windows=$(hyprctl clients -j | jq '[.[] | select(.class=="os-ws-test")] | length') active=$(hyprctl activeworkspace -j | jq -r .id) rules=$(hyprctl workspacerules -j | jq -c 'map(.workspaceString)')"

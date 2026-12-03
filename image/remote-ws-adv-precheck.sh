#!/bin/bash
# Read-only pre-check for the adversarial verification of os-ws (no changes).
export XDG_RUNTIME_DIR=/run/user/1000
export HYPRLAND_INSTANCE_SIGNATURE=$(ls -t /run/user/1000/hypr | head -1)
echo "sig=$HYPRLAND_INSTANCE_SIGNATURE"
echo "active ws: $(hyprctl activeworkspace -j | jq -r .id)"
hyprctl clients -j | jq -c '[.[] | {class, ws: .workspace.id}]'
echo "os-ws processes: $(pgrep -fa os-ws | grep -v pgrep | cut -c1-100)"
ls -la /tmp/ws-test /tmp/ws-adv 2>&1 | head -5
df -h /tmp / | tail -2
command -v os-term jq python3
ls /usr/local/bin/os-ws /etc/os/workspaces 2>&1

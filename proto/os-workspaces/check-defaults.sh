#!/bin/bash
# Validates the shipped defaults (image/rootfs/etc/os/workspaces) with the built os-ws, in temp dirs.
set -u
B=/home/cnr/os-proto/target-ws/release/os-ws
D=$(mktemp -d)
export OS_WS_DEFAULTS_DIR=/mnt/c/Users/Cnr/Desktop/os/image/rootfs/etc/os/workspaces
export OS_WS_STATE_DIR=$D/state OS_WS_CONFIG_DIR=$D/config OS_WS_HOME=$D/home OS_WS_CTL=$D/none.sock
export OS_WS_ARTIFACTS=$D/art OS_WS_MCP=$D/none OS_WS_CONSENT=$D/c.json OS_WS_CONFIRMED=$D/h.json
unset HYPRLAND_INSTANCE_SIGNATURE
mkdir -p $D/home
$B sync --no-reload; echo "exit=$?"
cat $D/state/layout.txt
$B list; echo "exit=$?"
echo "--- prompt work (no shell -> still prints; budget counted)"
$B prompt compose work --reason entry --lang tr; echo "exit=$?"
echo "--- prompt fun (empty brief)"
$B prompt compose fun --reason entry | sed -n '7,9p'
echo "--- prompt focus (fixed policy -> exit 3)"; $B prompt compose focus --reason entry; echo "exit=$?"
$B budget
ls -la $D/home
rm -rf $D

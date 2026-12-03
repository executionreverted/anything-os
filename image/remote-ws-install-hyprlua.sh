#!/bin/bash
# Installs the workspace part of hyprland.lua (binds 1-9 + safe_load of /etc/os/workspaces/os-slots.lua)
# atomically: only if the VM's current file equals the previous repo version (or already the new one).
# Inputs (scp'd first): /tmp/hyprland.lua.ws (new), /tmp/hyprland.lua.ws-old (previous repo version).
# Writes hyprland.lua.ws-new next to the target, mv's it into place, then `hyprctl reload`.
set -u
export XDG_RUNTIME_DIR=/run/user/1000
export HYPRLAND_INSTANCE_SIGNATURE=$(ls -t /run/user/1000/hypr | head -1)
DST=/etc/os/hypr/hyprland.lua
NEW=/tmp/hyprland.lua.ws
OLD=/tmp/hyprland.lua.ws-old
[ -f "$NEW" ] && [ -f "$OLD" ] || { echo "missing inputs"; exit 1; }
if cmp -s "$DST" "$NEW"; then
  echo "already installed"
elif cmp -s "$DST" "$OLD"; then
  sudo -n true 2>/dev/null || { echo "sudo needs a password; not installing"; exit 1; }
  sudo install -o root -g root -m 0644 "$NEW" "$DST.ws-new" && sudo mv -f "$DST.ws-new" "$DST" && echo "installed"
else
  echo "VM hyprland.lua differs from the expected previous version; not touching it. Diff (VM -> previous repo):"
  diff "$DST" "$OLD" | head -40
  exit 1
fi
hyprctl reload
sleep 1
echo "config errors: [$(hyprctl configerrors | tr -d '\n')]"
echo "workspace binds:"; hyprctl binds -j | jq -r '.[] | select(.modmask==64 and (.key|test("^[1-9]$"))) | "\(.key) \(.dispatcher) \(.arg)"' | head -9
echo "SUPER+SHIFT binds:"; hyprctl binds -j | jq -r '.[] | select(.modmask==65 and (.key|test("^[1-9]$"))) | .key' | tr '\n' ' '; echo
echo "other binds still present:"; hyprctl binds -j | jq -r '.[] | select(.modmask==64) | .key' | grep -E '^(Return|Q|Space|B|F)$' | tr '\n' ' '; echo
ls -la /etc/os/workspaces 2>&1 | head -3

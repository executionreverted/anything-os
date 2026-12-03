#!/bin/bash
# Installs the workspaces wiring in the VM (docs/workspaces.md 18.7 item 4): os-ws, os-mcp and os-settings,
# /etc/os/workspaces/*, /etc/os/opencode.json, then `hyprctl reload`, the fixed tiles and the supervisor.
# os-shell is not installed here: deploy-shell.sh replaces it (that restarts the shell).
# Runs in the VM as cnr with passwordless sudo. Inputs, scp'd to /tmp/ws-install/ first:
#   bin/os-ws bin/os-mcp bin/os-settings          (target-linux/release; any may be left out)
#   etc/workspaces/*                              (image/rootfs/etc/os/workspaces/)
#   etc/opencode.json                             (image/rootfs/etc/os/opencode.json)
#   etc/hyprland.lua etc/hyprland.lua.old         (optional: new and the previous repo version; installed
#                                                  only when the VM file equals the previous one)
set -u
SRC=/tmp/ws-install
export XDG_RUNTIME_DIR=/run/user/1000
export HYPRLAND_INSTANCE_SIGNATURE=$(ls -t /run/user/1000/hypr | head -1)
[ -d "$SRC" ] || { echo "missing $SRC"; exit 1; }
sudo -n true 2>/dev/null || { echo "sudo needs a password; not installing"; exit 1; }

for b in os-ws os-mcp os-settings; do
  if [ -f "$SRC/bin/$b" ]; then
    sudo install -o root -g root -m 755 "$SRC/bin/$b" "/usr/local/bin/$b.new" && sudo mv -f "/usr/local/bin/$b.new" "/usr/local/bin/$b" && echo "installed /usr/local/bin/$b"
  fi
done

if [ -d "$SRC/etc/workspaces" ]; then
  sudo install -d -o root -g root -m 755 /etc/os/workspaces
  for f in "$SRC"/etc/workspaces/*; do
    sudo install -o root -g root -m 644 "$f" "/etc/os/workspaces/$(basename "$f")"
  done
  echo "installed /etc/os/workspaces: $(ls /etc/os/workspaces | tr '\n' ' ')"
fi

if [ -f "$SRC/etc/opencode.json" ]; then
  jq -e . "$SRC/etc/opencode.json" >/dev/null || { echo "opencode.json is not valid JSON; not installed"; exit 1; }
  sudo install -o root -g root -m 644 "$SRC/etc/opencode.json" /etc/os/opencode.json && echo "installed /etc/os/opencode.json"
fi

if [ -f "$SRC/etc/hyprland.lua" ] && [ -f "$SRC/etc/hyprland.lua.old" ]; then
  DST=/etc/os/hypr/hyprland.lua
  if cmp -s "$DST" "$SRC/etc/hyprland.lua"; then
    echo "hyprland.lua already installed"
  elif cmp -s "$DST" "$SRC/etc/hyprland.lua.old"; then
    sudo install -o root -g root -m 644 "$SRC/etc/hyprland.lua" "$DST.ws-new" && sudo mv -f "$DST.ws-new" "$DST" && echo "installed hyprland.lua"
  else
    echo "VM hyprland.lua differs from the previous repo version; left alone"
  fi
fi

hyprctl reload >/dev/null
sleep 1
echo "config errors: [$(hyprctl configerrors | tr -d '\n')]"
echo "debug:disable_logs = $(hyprctl getoption debug:disable_logs -j | jq -r '.int // .bool // .')"

/usr/local/bin/os-ws sync && echo "os-ws sync done"
DEFS=$HOME/.local/state/os/workspaces/defs.json
[ -f "$DEFS" ] && /usr/local/bin/os-mcp seed-fixed --defs "$DEFS"

if pgrep -f "os-ws daemon" >/dev/null; then
  echo "os-ws daemon already running (a new binary takes over at the next Hyprland start)"
else
  setsid -f /usr/local/bin/os-ws daemon --supervise >/dev/null 2>&1 </dev/null
  sleep 1
  pgrep -af "os-ws daemon" || echo "WARNING: os-ws daemon did not start"
fi
/usr/local/bin/os-ws status

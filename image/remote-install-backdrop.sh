#!/bin/bash
# Installs os-backdrop (the light field under the desktop) and its session pieces from /tmp. Restarts
# nothing; running it again is harmless. Files it takes, each only when present (copied by the lead):
#   /tmp/os-backdrop.new         -> /usr/local/bin/os-backdrop
#   /tmp/os-backdrop-start.new   -> /usr/local/bin/os-backdrop-start   (supervisor)
#   /tmp/os-shell-start.new      -> /usr/local/bin/os-shell-start      (starts the supervisor next session)
#   /tmp/hyprland.lua.new        -> /etc/os/hypr/hyprland.lua           (layer rules; config reload only)
# Usage: remote-install-backdrop.sh [start]
#   start: also launches the supervisor now, through Hyprland, but only when the running shell already
#          has its desktop on the Bottom layer (level 1); with the old shell the field would cover it.
set -u
export XDG_RUNTIME_DIR=/run/user/$(id -u)
export HYPRLAND_INSTANCE_SIGNATURE=$(ls -t "$XDG_RUNTIME_DIR/hypr" 2>/dev/null | head -1)

# put <src> <dst> <mode>: atomic replace (a running binary keeps its old inode); CRLF stripped from scripts.
put() {
  local src=$1 dst=$2 mode=$3
  [ -f "$src" ] || return 1
  case "$dst" in *.lua|*-start) sed -i 's/\r$//' "$src" ;; esac
  if cmp -s "$src" "$dst"; then
    echo "unchanged $dst"
    rm -f "$src"
    return 1
  fi
  sudo install -m "$mode" "$src" "$dst.new-tmp" && sudo mv -f "$dst.new-tmp" "$dst" && rm -f "$src" && echo "installed $dst"
}

put /tmp/os-backdrop.new /usr/local/bin/os-backdrop 755
put /tmp/os-backdrop-start.new /usr/local/bin/os-backdrop-start 755
put /tmp/os-shell-start.new /usr/local/bin/os-shell-start 755
if put /tmp/hyprland.lua.new /etc/os/hypr/hyprland.lua 644 && [ -n "$HYPRLAND_INSTANCE_SIGNATURE" ]; then
  hyprctl reload >/dev/null && echo "hyprland config reloaded"
fi

[ -x /usr/local/bin/os-backdrop ] || { echo "os-backdrop is not installed"; exit 1; }
missing=$(ldd /usr/local/bin/os-backdrop | grep 'not found')
[ -z "$missing" ] && echo "ldd: no missing libraries" || echo "ldd: MISSING $missing"

layer_of() {
  hyprctl layers -j | jq -r --arg ns "$1" \
    '[.[] | .levels | to_entries[] | select(any(.value[]; .namespace == $ns)) | .key] | first // "none"'
}

if [ "${1:-}" = start ]; then
  [ -n "$HYPRLAND_INSTANCE_SIGNATURE" ] || { echo "no Hyprland session"; exit 1; }
  desk=$(layer_of os-desktop)
  if [ "$desk" != 1 ]; then
    echo "not starting: os-desktop is on layer level $desk (needs 1: deploy the new os-shell first)"
    exit 1
  fi
  mkdir -p "$XDG_RUNTIME_DIR/os"
  if flock -n "$XDG_RUNTIME_DIR/os/backdrop.lock" true; then
    hyprctl dispatch 'hl.dsp.exec_cmd("/usr/local/bin/os-backdrop-start")' >/dev/null && echo "supervisor started"
    sleep 3
  else
    echo "supervisor already running"
  fi
fi

if pgrep -x os-backdrop >/dev/null; then
  echo "os-backdrop pid $(pgrep -xo os-backdrop), tier $(cat "$XDG_RUNTIME_DIR/os/gfx-tier" 2>/dev/null || echo '?')"
  echo "layers: os-backdrop $(layer_of os-backdrop), os-desktop $(layer_of os-desktop), os-dock $(layer_of os-dock), os-bar $(layer_of os-bar)"
  /usr/local/bin/os-backdrop ctl ping
  tail -n 4 "$HOME/.local/state/os-backdrop.log" 2>/dev/null
else
  echo "os-backdrop is not running"
fi

# Usage: bash remote-shell-shot.sh <name> <seconds> [inbox line...]
# Writes the inbox line (if any) for os-shell, waits, and takes a grim screenshot to /tmp/shot-<name>.png.
# Never closes windows or kills anything.
export XDG_RUNTIME_DIR=/run/user/1000
export WAYLAND_DISPLAY=$(cd /run/user/1000 && ls -t | grep -E '^wayland-[0-9]+$' | head -1)
name="$1"; secs="$2"; shift 2
if [ $# -gt 0 ]; then echo "$*" >> ~/.local/state/os-shell/inbox; fi
sleep "$secs"
grim "/tmp/shot-$name.png" && echo "shot /tmp/shot-$name.png"

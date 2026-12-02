# Usage: bash remote-shell-ws.sh <name> <seconds> [inbox line...]
# Briefly switches to an empty workspace so the desktop layer is visible, optionally writes an inbox
# line for os-shell, waits, takes /tmp/shot-<name>.png and switches back. Closes nothing.
export XDG_RUNTIME_DIR=/run/user/1000
export WAYLAND_DISPLAY=$(cd /run/user/1000 && ls -t | grep -E '^wayland-[0-9]+$' | head -1)
export HYPRLAND_INSTANCE_SIGNATURE=$(ls -t /run/user/1000/hypr | head -1)
name="$1"; secs="$2"; shift 2
back=$(hyprctl activeworkspace -j | sed -n 's/^ *"id": \(-\?[0-9]*\),.*/\1/p' | head -1)
hyprctl dispatch "hl.dsp.focus({ workspace = 9 })" >/dev/null
if [ $# -gt 0 ]; then echo "$*" >> ~/.local/state/os-shell/inbox; fi
sleep "$secs"
grim "/tmp/shot-$name.png" && echo "shot /tmp/shot-$name.png"
[ -n "$back" ] && hyprctl dispatch "hl.dsp.focus({ workspace = $back })" >/dev/null
echo "back on workspace $back"

# Runs a command in Hyprland (optional), waits and takes a screenshot. Usage: bash remote-hypr-shot.sh [command...]
export XDG_RUNTIME_DIR=/run/user/1000
export HYPRLAND_INSTANCE_SIGNATURE=$(ls -t /run/user/1000/hypr | head -1)
# Hyprland's own socket (newest wayland-N)
export WAYLAND_DISPLAY=$(cd /run/user/1000 && ls -t | grep -E '^wayland-[0-9]+$' | head -1)
if [ $# -gt 0 ]; then hyprctl dispatch "hl.dsp.exec_cmd('$*')" 2>&1 | head -2; fi
sleep 4
hyprctl clients 2>/dev/null | grep -E '^Window|class:|floating:|size:' | head -16
grim /tmp/screen.png && echo "screenshot taken"

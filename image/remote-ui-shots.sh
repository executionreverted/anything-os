# Takes UI screenshots: the desktop, then a tile opened in the detail view (via /open <id>).
# Usage: bash remote-ui-shots.sh <tile-id>
export XDG_RUNTIME_DIR=/run/user/1000
export WAYLAND_DISPLAY=$(cd /run/user/1000 && ls -t | grep -E '^wayland-[0-9]+$' | head -1)
export HYPRLAND_INSTANCE_SIGNATURE=$(ls -t /run/user/1000/hypr | head -1)
# Close the test terminal so the desktop is visible.
sleep 2
grim /tmp/shot-desktop.png && echo "desktop screenshot taken"
echo "/open ${1:-os-clock}" >> ~/.local/state/os-shell/inbox
sleep 2
grim /tmp/shot-expanded.png && echo "expanded screenshot taken"
echo "/open-close" > /dev/null
ls ~/artifacts

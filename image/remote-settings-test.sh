# Opens /tmp/os-settings once per section, screenshots each, then closes only those instances.
# Read-only: nothing is clicked, so no display/network/language/sound change happens.
export XDG_RUNTIME_DIR=/run/user/1000
export WAYLAND_DISPLAY=$(cd /run/user/1000 && ls -t | grep -E '^wayland-[0-9]+$' | head -1)
export HYPRLAND_INSTANCE_SIGNATURE=$(ls -t /run/user/1000/hypr | head -1)
chmod +x /tmp/os-settings
SECTIONS=${1:-"1 2 3 4 5 6 7"}
EXTRA=${2:-}   # e.g. OS_LANG=tr (env only; nothing is written)
for n in $SECTIONS; do
  hyprctl dispatch "hl.dsp.exec_cmd(\"env $EXTRA OS_SETTINGS_SECTION=$n RUST_LOG=warn /tmp/os-settings >/tmp/os-settings-$n.log 2>&1\")" >/dev/null 2>&1
  sleep 4
  hyprctl clients | grep -q "class: os-settings" && echo "section $n: window up" || echo "section $n: NO WINDOW"
  grim /tmp/shot-settings-$n${EXTRA:+-x}.png
  pkill -f '^/tmp/os-settings' ; sleep 1
  tail -n 3 /tmp/os-settings-$n.log
done
ls -la ~/.config/os/

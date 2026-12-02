# Opens os-term as a normal Hyprland window and takes a screenshot (does not close other windows).
export XDG_RUNTIME_DIR=/run/user/1000
export WAYLAND_DISPLAY=$(cd /run/user/1000 && ls -t | grep -E '^wayland-[0-9]+$' | head -1)
export HYPRLAND_INSTANCE_SIGNATURE=$(ls -t /run/user/1000/hypr | head -1)
hyprctl dispatch 'hl.dsp.exec_cmd("os-term")' >/dev/null 2>&1
sleep 3
hyprctl clients | grep -E "class: os-terminal" && echo "os-term window is up"
grim /tmp/shot-term.png && echo "screenshot taken"
pgrep -a os-term | head -2

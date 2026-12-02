# Waits, shows the tail of the log and takes a screenshot. Usage: bash remote-shot.sh [seconds]
sleep "${1:-20}"
grep -aE '\[inbox\]|\[system\]|\[agent\]|\[canvas\]|\[prompt done\]|panic' ~/.local/state/os-shell.log | sed 's/^\[[^]]*\] *//' | tail -n 8
ls ~/artifacts
XDG_RUNTIME_DIR=/run/user/1000 WAYLAND_DISPLAY=wayland-0 grim /tmp/screen.png && echo "screenshot taken"

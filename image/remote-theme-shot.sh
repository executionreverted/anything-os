#!/bin/bash
# Installs a new /usr/local/bin/os-theme from /tmp/os-theme.new and re-applies (screenshot in /tmp/theme-shot.png).
export XDG_RUNTIME_DIR=/run/user/1000
export WAYLAND_DISPLAY=$(cd /run/user/1000 && ls -t | grep -E '^wayland-[0-9]+$' | head -1)
export HYPRLAND_INSTANCE_SIGNATURE=$(ls -t /run/user/1000/hypr | head -1)
export DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/1000/bus
[ -f /tmp/os-theme.new ] && sudo install -m755 /tmp/os-theme.new /usr/local/bin/os-theme
os-theme apply | tr '\n' ' '; echo; hyprctl configerrors
grim /tmp/theme-shot.png && echo shot

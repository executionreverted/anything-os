# Installs fuzzel + playerctl, renders the theme (fuzzel.ini), reloads Hyprland, opens the launcher for a screenshot.
set -u
sudo pacman -S --needed --noconfirm fuzzel playerctl >/dev/null 2>&1 && echo "packages ok"
[ -f /tmp/os-theme.new ] && sudo install -m 755 /tmp/os-theme.new /usr/local/bin/os-theme
if [ -f /tmp/hyprland.lua.new ]; then
  sudo install -m 644 /tmp/hyprland.lua.new /etc/os/hypr/.hyprland.lua.tmp && sudo mv -f /etc/os/hypr/.hyprland.lua.tmp /etc/os/hypr/hyprland.lua
fi
export XDG_RUNTIME_DIR=/run/user/1000
export WAYLAND_DISPLAY=$(cd /run/user/1000 && ls -t | grep -E '^wayland-[0-9]+$' | head -1)
export HYPRLAND_INSTANCE_SIGNATURE=$(ls -t /run/user/1000/hypr | head -1)
os-theme apply | tail -3
hyprctl reload >/dev/null && hyprctl configerrors
ls -la ~/.config/fuzzel/fuzzel.ini
hyprctl dispatch 'hl.dsp.exec_cmd("fuzzel")' >/dev/null; sleep 1.5
grim /tmp/shot-launcher.png && echo "screenshot taken"
pkill -x fuzzel

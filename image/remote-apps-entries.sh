# Installs app desktop entries + icons from /tmp/apps.tar, re-renders the icon theme, screenshots the launcher.
set -u
# Windows tar records entries as 777: let the umask set the modes.
sudo tar -xf /tmp/apps.tar -C / --no-same-owner --no-same-permissions && echo "entries + icons installed"
[ -f /tmp/os-theme.new ] && sudo install -m 755 /tmp/os-theme.new /usr/local/bin/os-theme
sudo -n /usr/local/bin/os-theme apply >/dev/null 2>&1; os-theme apply | tail -2
sudo gtk-update-icon-cache -f /usr/share/icons/OS-Mono 2>/dev/null
export XDG_RUNTIME_DIR=/run/user/1000
export WAYLAND_DISPLAY=$(cd /run/user/1000 && ls -t | grep -E '^wayland-[0-9]+$' | head -1)
export HYPRLAND_INSTANCE_SIGNATURE=$(ls -t /run/user/1000/hypr | head -1)
hyprctl dispatch 'hl.dsp.exec_cmd("fuzzel")' >/dev/null; sleep 1.5
grim -g "700,250 520x480" /tmp/shot-launcher.png && echo "screenshot taken"
pkill -x fuzzel

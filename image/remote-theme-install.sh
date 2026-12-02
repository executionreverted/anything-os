#!/bin/bash
# Installs the theme layer files from /tmp/theme-files.tar into the running VM and applies it.
set -u
export XDG_RUNTIME_DIR=/run/user/1000
export WAYLAND_DISPLAY=$(cd /run/user/1000 && ls -t | grep -E '^wayland-[0-9]+$' | head -1)
export HYPRLAND_INSTANCE_SIGNATURE=$(ls -t /run/user/1000/hypr | head -1)
export DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/1000/bus
rm -rf /tmp/tf && mkdir -p /tmp/tf && tar -xf /tmp/theme-files.tar -C /tmp/tf
[ -f /boot/grub/grub.cfg.pre-theme ] || sudo cp /boot/grub/grub.cfg /boot/grub/grub.cfg.pre-theme
sudo install -Dm644 /tmp/tf/etc/os/theme/theme.toml /etc/os/theme/theme.toml
sudo install -Dm644 /tmp/tf/etc/os/theme/AGENT.md /etc/os/theme/AGENT.md
sudo install -Dm644 /tmp/tf/etc/profile.d/os-theme.sh /etc/profile.d/os-theme.sh
sudo install -Dm755 /tmp/tf/usr/local/bin/os-theme /usr/local/bin/os-theme
sudo install -Dm755 /tmp/tf/usr/local/bin/os-lock /usr/local/bin/os-lock
# hyprland.lua: atomic replace in the same folder
sudo install -m644 /tmp/tf/etc/os/hypr/hyprland.lua /etc/os/hypr/.hyprland.lua.new
sudo mv -f /etc/os/hypr/.hyprland.lua.new /etc/os/hypr/hyprland.lua
echo "== apply"
time os-theme apply
echo "== configerrors"; hyprctl configerrors
for o in general:border_size general:gaps_out decoration:rounding decoration:shadow:enabled misc:background_color; do echo "$o: $(hyprctl getoption $o | head -1)"; done
hyprctl getoption general:col.active_border | head -2
echo "== grub"; cat /etc/default/grub.d/os-theme.cfg; ls -la /boot/grub/themes/os; grep -n "theme\|vt.default" /boot/grub/grub.cfg | head; sudo grub-script-check /boot/grub/grub.cfg && echo grub-ok
echo "== diff/get"; os-theme diff; os-theme get accent radius; ls ~/attic 2>/dev/null | tail -3
tail -2 ~/.bashrc

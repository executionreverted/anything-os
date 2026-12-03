# Installs os-icons, its pacman hook and the os-theme that calls it from /tmp/icons.tar, then renders
# system and user targets without reloading Hyprland or touching the running shell. Idempotent.
set -u
command -v rsvg-convert >/dev/null || { echo "rsvg-convert missing: install librsvg"; exit 1; }
rm -rf /tmp/icons && mkdir -p /tmp/icons && tar -xf /tmp/icons.tar -C /tmp/icons --no-same-owner
cd /tmp/icons
# Windows tar records every entry as 777: install with explicit modes.
sudo install -m 755 usr/local/bin/os-icons /usr/local/bin/os-icons
sudo install -m 755 usr/local/bin/os-theme /usr/local/bin/os-theme
sudo install -Dm 644 etc/pacman.d/hooks/os-icons.hook /etc/pacman.d/hooks/os-icons.hook
sudo install -Dm 644 usr/share/icons/OS-Mono/index.theme /usr/share/icons/OS-Mono/index.theme
# System targets with the user's colours (runs os-icons --system), then the user targets (fuzzel.ini, os-icons --user).
sudo -n bash /usr/local/bin/os-theme system --user-file "$HOME/.config/os/theme.toml" | grep -v '^file='
time sudo -n /usr/local/bin/os-icons --system
bash /usr/local/bin/os-theme auto
time os-icons --user
ls -l /usr/local/bin/os-icons /usr/local/bin/os-theme /etc/pacman.d/hooks/os-icons.hook
ls /usr/share/icons/OS-Mono/128x128/apps

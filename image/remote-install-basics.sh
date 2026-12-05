#!/bin/bash
# Installs the basic desktop tools on a running system without touching the session (no restarts, no
# windows): packages, default apps, launcher entries, viewer configs, theme renderers. Idempotent.
# Usage: send image/rootfs as /tmp/basics.tar (tar -cf basics.tar -C image/rootfs .), then run this.
set -u
PKGS="firefox xdg-utils imv mpv zathura zathura-pdf-poppler mousepad wl-clipboard slurp unzip 7zip
      noto-fonts-cjk noto-fonts-emoji"
FILES="etc/xdg/mimeapps.list etc/mpv/mpv.conf etc/zathurarc etc/os/theme/AGENT.md
       usr/share/applications/os-files.desktop usr/local/share/applications/mpv.desktop
       usr/local/share/applications/org.xfce.mousepad.desktop usr/local/share/applications/org.pwmt.zathura.desktop
       usr/local/share/applications/gtk3-demo.desktop usr/local/share/applications/gtk3-icon-browser.desktop
       usr/local/share/applications/gtk3-widget-factory.desktop usr/local/share/applications/qv4l2.desktop
       usr/local/share/applications/qvidcap.desktop usr/share/glib-2.0/schemas/90_os-mousepad.gschema.override"

echo "== packages"
# -S without -y: installs from the current sync database, never a partial upgrade.
# shellcheck disable=SC2086
sudo pacman -S --needed --noconfirm $PKGS 2>&1 | grep -vE 'permissions differ|^filesystem: ' | tail -3
for p in $PKGS; do pacman -Qq "$p" >/dev/null 2>&1 || echo "MISSING $p"; done
for b in /usr/bin/firefox /usr/bin/imv-wayland /usr/bin/mpv /usr/bin/zathura /usr/lib/zathura/*.so \
         /usr/bin/mousepad /usr/bin/wl-copy /usr/bin/slurp /usr/bin/7z /usr/bin/unzip; do
  ldd "$b" 2>/dev/null | grep -q 'not found' && echo "BROKEN $b: $(ldd "$b" | grep 'not found' | tr -s ' \t\n' ' ')"
done

echo "== files"
[ -f /tmp/basics.tar ] || { echo "missing /tmp/basics.tar"; exit 1; }
rm -rf /tmp/basics && mkdir -p /tmp/basics && tar -xf /tmp/basics.tar -C /tmp/basics
for f in $FILES; do
  [ -f "/tmp/basics/$f" ] || { echo "not in the tar: $f"; exit 1; }
  sudo install -Dm644 "/tmp/basics/$f" "/$f"
done
sudo install -Dm755 /tmp/basics/usr/bin/os-theme /usr/bin/os-theme
sudo update-desktop-database -q /usr/local/share/applications
sudo glib-compile-schemas /usr/share/glib-2.0/schemas
rm -rf /tmp/basics
echo "installed $(echo $FILES | wc -w) files + os-theme"

echo "== theme (user targets now, system targets in the background; no live reload)"
export XDG_RUNTIME_DIR=/run/user/$(id -u)
export DBUS_SESSION_BUS_ADDRESS=unix:path=$XDG_RUNTIME_DIR/bus
os-theme auto
ls ~/.config/imv/config ~/.config/mpv/mpv.conf ~/.config/zathura/zathurarc \
   ~/.local/share/gtksourceview-4/styles/os-mono.xml
echo "mousepad scheme: $(gsettings get org.xfce.mousepad.preferences.view color-scheme 2>/dev/null)"

echo "== default apps"
for t in x-scheme-handler/https text/html inode/directory image/png video/mp4 audio/mpeg application/pdf text/plain; do
  printf '%-24s %s\n' "$t" "$(xdg-mime query default "$t")"
done

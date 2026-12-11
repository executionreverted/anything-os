# Installs the files from /tmp/rootfs.tar onto the system (sent by dev.ps1 sync).
set -e
# sudoers drop-ins never come through this tar: Windows tar makes every entry world-writable, and sudo
# stops reading its configuration at such a file. They are checked and installed 0440 below.
sudo tar -xf /tmp/rootfs.tar -C / --no-same-owner --exclude=./etc/sudoers.d --exclude=etc/sudoers.d
rm -rf /tmp/os-sudoers && mkdir -p /tmp/os-sudoers
tar -xf /tmp/rootfs.tar -C /tmp/os-sudoers --no-same-owner --wildcards '*etc/sudoers.d/*' 2>/dev/null || true
for f in /tmp/os-sudoers/etc/sudoers.d/*; do
  [ -f "$f" ] || continue
  if sudo visudo -cqf "$f"; then
    sudo install -o root -g root -m 440 "$f" "/etc/sudoers.d/${f##*/}"
  else
    echo "skipped /etc/sudoers.d/${f##*/}: visudo refused it"
  fi
done
rm -rf /tmp/os-sudoers
# Windows tar records every entry as world-writable (777, /usr and /etc included): give the rootfs
# entries the modes build-image.sh gives them (dirs 755, files 644, scripts 755).
tar -tf /tmp/rootfs.tar | sed 's|^\./||; s|/$||' | grep -v '^$' | grep -v '^etc/sudoers.d' | sed 's|^|/|' > /tmp/rootfs.list
sudo bash -c 'while read -r p; do if [ -d "$p" ]; then chmod 755 "$p"; else chmod 644 "$p"; fi; done < /tmp/rootfs.list'
# The archive's "./" entry is / itself (the list above drops it as an empty path): never leave / 777.
sudo chmod 755 /
# polkit only reads rules from a directory its daemon can enter; keep the package's mode.
sudo chown root:polkitd /etc/polkit-1/rules.d 2>/dev/null && sudo chmod 750 /etc/polkit-1/rules.d
# The OS's programs and root helpers from the archive (never a blanket chmod over /usr/bin: sudo, su and
# passwd keep their setuid bits).
grep -E '^/usr/(bin|lib/os/bin)/os-[^/]+$' /tmp/rootfs.list | sudo xargs -r chmod 755
sudo chown root:root /etc/os/opencode.json 2>/dev/null || true
sudo systemctl daemon-reload
# tar replaces hyprland.lua by unlink + create; Hyprland's file watcher can reload in that gap and keep
# showing "cannot open /etc/os/hypr/hyprland.lua". Reload once the files are in place.
if sig=$(ls -t "/run/user/$(id -u)/hypr" 2>/dev/null | head -1) && [ -n "$sig" ]; then
  XDG_RUNTIME_DIR="/run/user/$(id -u)" HYPRLAND_INSTANCE_SIGNATURE="$sig" hyprctl reload >/dev/null || true
fi
echo "rootfs applied: $(grep -c . /tmp/rootfs.list) entries"
echo "note: os-session changes take effect when the shell session restarts (when os-session runs again)"

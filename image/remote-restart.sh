#!/bin/bash
# Runs on the development machine after `dev.ps1 deploy` sent the new programs (/tmp/<name>.new), the
# OS's scripts, root helpers, app entries, polkit actions, shipped theme files, the default Neovim config and
# the login hooks (/tmp/os-usr.tar) and the Hyprland config (/tmp/hyprland.lua.new, /tmp/binds.lua.new).
# Installs them under /usr (bin, lib/os/bin, share) and /etc/profile.d, and restarts only what changed.
#
# Machines set up before the move to /usr keep working: remote-migrate-prefix.sh (step 3) links the old
# /usr/local/{bin,sbin} names to the new paths.
set -u
BIN=/usr/bin
HELPERS=/usr/lib/os/bin

# put SRC DEST MODE: install next to DEST, then rename over it (a running program keeps its old inode,
# a reader never sees a half-written file). Prints DEST when it changed.
put() {
  if [ -f "$2" ] && [ ! -L "$2" ] && cmp -s "$1" "$2"; then
    sudo chmod "$3" "$2"
    return 1
  fi
  sudo install -D -m "$3" "$1" "$2.os-new" && sudo mv -fT "$2.os-new" "$2" && echo "installed $2"
}

# 1. Scripts, root helpers, entries and polkit actions, before the programs and the Hyprland config
#    that call them.
if [ -f /tmp/os-usr.tar ]; then
  rm -rf /tmp/os-usr && mkdir -p /tmp/os-usr
  tar -xf /tmp/os-usr.tar -C /tmp/os-usr --no-same-owner
  for f in /tmp/os-usr/usr/bin/os-* /tmp/os-usr/usr/lib/os/bin/os-*; do
    [ -f "$f" ] && put "$f" "${f#/tmp/os-usr}" 755
  done
  for f in /tmp/os-usr/usr/share/applications/os-*.desktop /tmp/os-usr/usr/share/mime/packages/os-*.xml \
           /tmp/os-usr/usr/share/polkit-1/actions/org.os.*.policy /tmp/os-usr/usr/share/os/themes/*/theme.toml \
           /tmp/os-usr/usr/lib/systemd/user/os-*.service /tmp/os-usr/usr/lib/systemd/user/os-*.timer; do
    [ -f "$f" ] && put "$f" "${f#/tmp/os-usr}" 644
  done
  # The default Neovim config (os-nvim-setup copies it into a home without one) and the login hooks.
  if [ -d /tmp/os-usr/usr/share/os/nvim ]; then
    (cd /tmp/os-usr && find usr/share/os/nvim -type f) | while read -r f; do put "/tmp/os-usr/$f" "/$f" 644; done
  fi
  for f in /tmp/os-usr/etc/profile.d/os-*.sh; do
    [ -f "$f" ] && put "$f" "${f#/tmp/os-usr}" 644
  done
  # sudoers drop-ins (20-os-passwd): only one that visudo accepts, root-owned, 0440.
  for f in /tmp/os-usr/etc/sudoers.d/*-os-*; do
    [ -f "$f" ] || continue
    if sudo visudo -cqf "$f"; then
      sudo install -o root -g root -m 440 "$f" "${f#/tmp/os-usr}.os-new" && sudo mv -fT "${f#/tmp/os-usr}.os-new" "${f#/tmp/os-usr}" && echo "installed ${f#/tmp/os-usr}"
    else
      echo "skipped ${f#/tmp/os-usr}: visudo refused it"
    fi
  done
  rm -rf /tmp/os-usr
  rm -f /tmp/os-usr.tar
fi

# 2. The programs.
backdrop=
ws=
stt=
for b in os-shell os-mcp os-term os-files os-settings os-agents os-scroll os-note os-ws os-backdrop os-proof os-update os-stt os-bell os-bay os-view os-monitor os-disk os-snap os-models os-cut; do
  [ -f "/tmp/$b.new" ] || continue
  cur=$BIN/$b
  [ -e "$cur" ] || cur=/usr/local/bin/$b
  if ! cmp -s "/tmp/$b.new" "$cur"; then
    [ "$b" = os-backdrop ] && backdrop=1
    [ "$b" = os-ws ] && ws=1
    [ "$b" = os-stt ] && stt=1
  fi
  put "/tmp/$b.new" "$BIN/$b" 755 >/dev/null
  rm -f "/tmp/$b.new"
done
# The calendar sync helper is a helper, not on PATH (its user timer and vdirsyncer run it).
if [ -f /tmp/os-calendar-sync.new ]; then
  put /tmp/os-calendar-sync.new "$HELPERS/os-calendar-sync" 755 >/dev/null
  rm -f /tmp/os-calendar-sync.new
fi
# The password helper: Settings and setup run it through sudo -n (/etc/sudoers.d/20-os-passwd).
if [ -f /tmp/os-passwd.new ]; then
  put /tmp/os-passwd.new "$HELPERS/os-passwd" 755 >/dev/null
  rm -f /tmp/os-passwd.new
fi

# 3. Migration from /usr/local (remote-migrate-prefix.sh, sent along by dev.ps1).
[ -f /tmp/remote-migrate-prefix.sh ] && bash /tmp/remote-migrate-prefix.sh

# 4. Restart what changed.
# A new light field: its supervisor (os-backdrop-start) starts the new binary a second later.
[ -n "$backdrop" ] && pkill -x os-backdrop && echo "os-backdrop restarted"
# A new workspace daemon: its supervisor (os-ws daemon --supervise) starts the new binary again.
[ -n "$ws" ] && pkill -f '^/usr(/local)?/bin/os-ws daemon$' && echo "os-ws daemon restarted"
# A new dictation engine: stop the old server; the next dictation starts the new one.
[ -n "$stt" ] && pkill -x os-stt && echo "os-stt server stopped"
# Copy next to it, then rename (atomic), so Hyprland's file watcher never sees a missing config; then reload.
# binds.lua (the shortcut table hyprland.lua loads) goes in first.
changed=
for f in binds hyprland; do
  if [ -f /tmp/$f.lua.new ] && ! cmp -s /tmp/$f.lua.new /etc/os/hypr/$f.lua; then
    sudo install -m 644 /tmp/$f.lua.new /etc/os/hypr/.$f.lua.tmp && sudo mv -f /etc/os/hypr/.$f.lua.tmp /etc/os/hypr/$f.lua && changed=1
  fi
  rm -f /tmp/$f.lua.new
done
if [ -n "$changed" ]; then
  XDG_RUNTIME_DIR=/run/user/1000 HYPRLAND_INSTANCE_SIGNATURE=$(ls -t /run/user/1000/hypr | head -1) hyprctl reload >/dev/null && echo "hyprland config reloaded"
fi
# The shell: os-shell-start's loop starts it again. A session that began before the move runs the
# loop of /usr/local/bin/os-shell-start, whose /usr/local/bin/os-shell is now the link to /usr/bin/os-shell;
# the next session starts /usr/bin/os-shell-start directly.
pkill -x os-shell
sleep 4
if pgrep -x os-shell >/dev/null; then echo "os-shell restarted ($(readlink -f /proc/"$(pgrep -xo os-shell)"/exe))"; else echo "WARNING: os-shell is not running"; fi
grep -aE 'os-session|\[system\]|\[agent\]' ~/.local/state/os-shell.log | tail -n 4
# 5. Open apps still run their old program (a replaced binary shows as "(deleted)"). They are the
#    user's windows, so nothing is closed: one notification names them, to reopen when convenient.
stale=
for p in $(pgrep -u "$(id -u)" -x 'os-(term|files|settings|agents|scroll|note|proof|view|monitor|disk|snap|models|cut)' 2>/dev/null); do
  exe=$(readlink "/proc/$p/exe" 2>/dev/null) || continue
  case "$exe" in *" (deleted)") n=$(basename "${exe% (deleted)}"); case " $stale " in *" $n "*) ;; *) stale="$stale $n" ;; esac ;; esac
done
if [ -n "$stale" ]; then
  echo "open with the old version:$stale"
  XDG_RUNTIME_DIR=/run/user/1000 DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/1000/bus \
    notify-send -a os-update "Updated" "Reopen to use the new version:$stale" 2>/dev/null || true
fi

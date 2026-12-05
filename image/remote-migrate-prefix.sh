#!/bin/bash
# The move from /usr/local to /usr on a machine set up before it (the compat layer, for one release).
# Run by dev.ps1 after `sync` (remote-apply-rootfs.sh) and by remote-restart.sh during `deploy`, once
# the new files are in place. Idempotent: a second run changes nothing.
#
# Such a machine has every program in /usr/local/bin, the root helpers in /usr/local/sbin, and our app
# entries and tile file type in /usr/local/share. Its running session, its units and the configs os-theme
# rendered (hypridle.conf) still name those paths. So:
# 1. each /usr/local/bin/os-* and /usr/local/sbin/os-* is replaced (atomic rename) by a link to
#    /usr/bin/<name> or /usr/lib/os/bin/<name>; a program the deploy did not bring is copied there first.
#    Whatever still runs an old path gets the new program, and nothing breaks mid-session;
# 2. the old copies of our entries and file type go, once the new ones exist (the image's overrides of
#    other packages' entries stay in /usr/local/share/applications).
# Remove the links in the release after this one. image/check-prefix.sh keeps this file and
# remote-restart.sh as the only places that still name /usr/local/{bin,sbin}.
set -u
BIN=/usr/bin
HELPERS=/usr/lib/os/bin

# compat OLD_DIR NEW_DIR
compat() {
  local old name new
  for old in "$1"/os-*; do
    [ -e "$old" ] || [ -L "$old" ] || continue
    name=${old##*/}
    case $name in *.os-new|*.os-link) continue ;; esac
    new=$2/$name
    [ "$(readlink "$old")" = "$new" ] && continue
    if [ ! -e "$new" ]; then
      case $(readlink "$old") in
        # A program an OS update installed (a link into the update store): the new name links there too.
        /usr/lib/os/current/*) sudo ln -sfn "$(readlink "$old")" "$new.os-new" ;;
        *) sudo install -D -m 755 "$old" "$new.os-new" ;;
      esac && sudo mv -fT "$new.os-new" "$new" || continue
      echo "moved $old -> $new"
    fi
    sudo ln -sfn "$new" "$old.os-link" && sudo mv -fT "$old.os-link" "$old" && echo "compat link $old -> $new"
  done
}
compat /usr/local/bin "$BIN"
compat /usr/local/sbin "$HELPERS"

if [ -f /usr/share/applications/os-settings.desktop ] && compgen -G '/usr/local/share/applications/os-*.desktop' >/dev/null; then
  sudo rm -f /usr/local/share/applications/os-*.desktop && echo "removed the old app entries from /usr/local/share/applications"
  sudo update-desktop-database -q /usr/share/applications 2>/dev/null
  sudo update-desktop-database -q /usr/local/share/applications 2>/dev/null
fi
if [ -f /usr/share/mime/packages/os-tile.xml ] && [ -f /usr/local/share/mime/packages/os-tile.xml ]; then
  sudo rm -f /usr/local/share/mime/packages/os-tile.xml
  sudo update-mime-database /usr/local/share/mime >/dev/null 2>&1
  sudo update-mime-database /usr/share/mime >/dev/null 2>&1
  echo "moved the tile file type to /usr/share/mime"
fi
exit 0

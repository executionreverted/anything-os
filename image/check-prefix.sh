#!/bin/bash
# Fails when a tracked file still names the old install prefix: /usr/local/{bin,sbin,lib} or our entries
# and file type under /usr/local/share. The OS installs to /usr (proto/prefix.rs: programs and session
# scripts in /usr/bin, root helpers in /usr/lib/os/bin, entries and the mime type in /usr/share).
# Allowed:
# - the compat layer for machines set up before the move (remote-migrate-prefix.sh, remote-restart.sh);
# - /usr/local/share itself: the XDG default data folder (lookups of other programs' entries, icons and
#   fonts, and the image's overrides of other packages' entries in /usr/local/share/applications);
# - a line that says why with the marker "prefix-ok" (for example a PATH folder where npm -g installs).
# Usage: image/check-prefix.sh   (from anywhere in the checkout; exit 1 and the offending lines on failure)
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."

COMPAT='^(image/(remote-migrate-prefix\.sh|remote-restart\.sh|check-prefix\.sh)|RELEASE-CHECKLIST\.md):'
# Also the escaped form a JavaScript regex uses (polkit rules: \/usr\/local\/sbin\/).
PATTERN='usr/local/(s?bin|lib)([/"'"'"' ]|$)|usr/local/share/(applications/os-|mime)|usr[\]/local[\]/(s?bin|lib)'

bad=$(git grep -nIE "$PATTERN" -- . ':(exclude)docs' | grep -vE "$COMPAT" | grep -v 'prefix-ok' || true)
fail=0
if [ -n "$bad" ]; then
  echo "Old install prefix (use /usr/bin, /usr/lib/os/bin or /usr/share; see proto/prefix.rs):"
  echo "$bad"
  fail=1
fi
# The rootfs tree is laid out for the new prefix.
stale=$(git ls-files image/rootfs/usr/local | grep -v '^image/rootfs/usr/local/share/applications/' || true)
if [ -n "$stale" ]; then
  echo "Files under image/rootfs/usr/local (only overrides of other packages' entries may stay there):"
  echo "$stale"
  fail=1
fi
if git ls-files image/rootfs/usr/local/share/applications | grep -q '/os-[^/]*\.desktop$'; then
  echo "Our own entries belong in image/rootfs/usr/share/applications."
  fail=1
fi
[ "$fail" = 0 ] && echo "prefix check: ok"
exit "$fail"

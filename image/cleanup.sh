#!/bin/bash
# Deletes stale build outputs. Safe to run any time (run as root in WSL: some image files are root-owned).
#   - per-task cargo target dirs (/home/cnr/os-proto/target-*) except the shared target-linux, unless a running
#     cargo/rustc uses them or they changed in the last 6 hours (agents may still be building there)
#   - Windows-side cargo target dirs (proto/*/target): leftovers from early Windows builds
#   - image outputs: only the newest compressed image is kept; raw .img files, VHDX copies, boot test files go
# Usage: cleanup.sh [--dry-run]
set -uo pipefail
DRY=0
[ "${1:-}" = "--dry-run" ] && DRY=1
PROTO=/home/cnr/os-proto
BUILD=/home/cnr/os-build
REPO=/mnt/c/Users/Cnr/Desktop/os

freed=0
remove() {
  local path=$1 why=$2 kb
  [ -e "$path" ] || return
  kb=$(du -sk "$path" 2>/dev/null | cut -f1)
  freed=$((freed + ${kb:-0}))
  echo "remove $path ($((${kb:-0} / 1024)) MB, $why)"
  [ "$DRY" = 1 ] || rm -rf -- "$path"
}

in_use() { pgrep -af 'cargo|rustc' | grep -qF -- "$1"; }
recently_changed() { [ -n "$(find "$1" -maxdepth 3 -newermt '-6 hours' -print -quit 2>/dev/null)" ]; }

# Keeps only the newest file matching a glob in a folder (plus its .sha256), removes the rest.
keep_newest() {
  local dir=$1 pattern=$2 newest f
  newest=$(ls -t "$dir"/$pattern 2>/dev/null | head -1)
  for f in "$dir"/$pattern; do
    [ -e "$f" ] || continue
    [ "$f" = "$newest" ] && continue
    remove "$f" "older image"
    remove "$f.sha256" "older image checksum"
  done
  # Checksums whose image is gone.
  for f in "$dir"/*.sha256; do
    [ -e "$f" ] && [ ! -e "${f%.sha256}" ] && remove "$f" "orphan checksum"
  done
}

# 1. Per-task cargo target dirs.
for d in "$PROTO"/target-*; do
  [ -d "$d" ] || continue
  [ "$d" = "$PROTO/target-linux" ] && continue
  if in_use "$d"; then echo "keep $d (a build is running)"; continue; fi
  if recently_changed "$d"; then echo "keep $d (changed in the last 6 h)"; continue; fi
  remove "$d" "unused task target dir"
done

# 2. Windows-side target dirs.
for d in "$REPO"/proto/*/target; do
  [ -d "$d" ] && remove "$d" "old Windows build"
done

# 3. Images.
if [ -d "$BUILD/out" ]; then
  for f in "$BUILD"/out/*.img "$BUILD"/out/*.vhdx; do
    [ -e "$f" ] && remove "$f" "raw image / VHDX copy (the compressed image is kept)"
  done
  keep_newest "$BUILD/out" '*.img.xz'
fi
[ -d "$REPO/image/out" ] && keep_newest "$REPO/image/out" '*.img.xz'
for f in "$BUILD"/kboot "$BUILD"/OVMF_VARS.test.fd "$BUILD"/qemu-*.log; do
  [ -e "$f" ] && remove "$f" "boot test leftovers"
done

echo "freed $((freed / 1024)) MB$([ "$DRY" = 1 ] && echo ' (dry run)')"

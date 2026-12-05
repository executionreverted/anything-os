#!/bin/bash
# Packs the dist image (build-image.sh --dist) for a GitHub Release: xz-compressed, split into parts under
# GitHub's 2 GiB-per-asset limit, with SHA256SUMS over the whole file and every part.
# Usage: package-dist.sh IMAGE OUTDIR VERSION   -> OUTDIR/os-VERSION.img.xz[.partNN], SHA256SUMS
# Joining the parts: Linux/macOS  cat os-VERSION.img.xz.part* > os-VERSION.img.xz
#                    Windows      copy /b os-VERSION.img.xz.part00+os-VERSION.img.xz.part01 os-VERSION.img.xz
# Rufus, balenaEtcher and `xz -dc | dd` all take the joined .img.xz.
set -euo pipefail
IMG=${1:?image}
OUTDIR=${2:?output folder}
VERSION=${3:?version}
case $VERSION in *[!0-9A-Za-z.-]*|'') echo "bad version: $VERSION" >&2; exit 2 ;; esac
# 1900 MiB: under GitHub's 2 GiB per release asset with room to spare.
PART=1900M
NAME=os-$VERSION.img.xz

mkdir -p "$OUTDIR"
# -6 is xz's default; -9 saves ~2% more at four times the memory per thread.
xz -T0 -6 -k -c "$IMG" > "$OUTDIR/$NAME"
cd "$OUTDIR"
sha256sum "$NAME" > SHA256SUMS
size=$(stat -c %s "$NAME")
if [ "$size" -gt $((1900 * 1024 * 1024)) ]; then
  split -b "$PART" -d -a 2 "$NAME" "$NAME.part"
  sha256sum "$NAME".part* >> SHA256SUMS
  rm "$NAME"
fi
echo "raw $(stat -c %s "$IMG") bytes, xz $size bytes"
ls -la
cat SHA256SUMS

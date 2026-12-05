#!/bin/bash
# Packs the dist image (build-image.sh --dist) for download: one xz-compressed file and SHA256SUMS.
# Usage: package-dist.sh IMAGE OUTDIR VERSION   -> OUTDIR/os-VERSION.img.xz, OUTDIR/SHA256SUMS
# The image is hosted on Cloudflare R2 (upload-r2.sh), not on GitHub, so it is never split: GitHub's
# 2 GiB-per-asset limit does not apply. The release workflow signs SHA256SUMS with the update key
# (SHA256SUMS.minisig), so a mirror cannot swap the image. Checking a download:
#   minisign -Vm SHA256SUMS -p update.pub && sha256sum -c SHA256SUMS
# Rufus, balenaEtcher and `xz -dc os-VERSION.img.xz | dd of=/dev/sdX bs=4M` all take the .img.xz.
set -euo pipefail
IMG=${1:?image}
OUTDIR=${2:?output folder}
VERSION=${3:?version}
case $VERSION in *[!0-9A-Za-z.-]*|'') echo "bad version: $VERSION" >&2; exit 2 ;; esac
NAME=os-$VERSION.img.xz

mkdir -p "$OUTDIR"
# -6 is xz's default; -9 saves ~2% more at four times the memory per thread.
xz -T0 -6 -k -c "$IMG" > "$OUTDIR/$NAME"
cd "$OUTDIR"
sha256sum "$NAME" > SHA256SUMS
echo "raw $(stat -c %s "$IMG") bytes, xz $(stat -c %s "$NAME") bytes"
ls -la
cat SHA256SUMS

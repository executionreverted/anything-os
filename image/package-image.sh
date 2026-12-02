#!/bin/bash
# Compresses the image with xz, copies it to the Windows side (image/out) and writes a SHA256.
# Usage: package-image.sh [version]  -> image/out/os-<version>.img.xz
# (Rufus locks the existing file while open, so each version is written to a separate file name.)
set -euo pipefail
VER=${1:-v2}
NAME=os-$VER.img.xz
SRC=/home/cnr/os-build/out/os.img
DEST=/mnt/c/Users/Cnr/Desktop/os/image/out
mkdir -p "$DEST"
rm -f /home/cnr/os-build/test.img /home/cnr/os-build/dev.img
xz -T0 -3 -k -f -c "$SRC" > "/home/cnr/os-build/out/$NAME"
cp "/home/cnr/os-build/out/$NAME" "$DEST/$NAME"
cd "$DEST" && sha256sum "$NAME" > "$NAME.sha256"
ls -la "$DEST"
cat "$DEST/$NAME.sha256"

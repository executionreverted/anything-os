#!/bin/bash
# Compresses the image with xz, copies it to the Windows side (image/out) and writes a SHA256.
# Usage: package-image.sh  -> image/out/os-<date-time>.img.xz
# (Rufus locks the file it has open, so each build gets its own timestamped name; cleanup.sh keeps the newest.)
set -euo pipefail
NAME=os-$(date +%Y%m%d-%H%M).img.xz
SRC=/home/cnr/os-build/out/os.img
DEST=/mnt/c/Users/Cnr/Desktop/os/image/out
mkdir -p "$DEST"
rm -f /home/cnr/os-build/test.img /home/cnr/os-build/dev.img
xz -T0 -3 -k -f -c "$SRC" > "/home/cnr/os-build/out/$NAME"
cp "/home/cnr/os-build/out/$NAME" "$DEST/$NAME"
cd "$DEST" && sha256sum "$NAME" > "$NAME.sha256"
ls -la "$DEST"
cat "$DEST/$NAME.sha256"

# Old images and stale build dirs go once the new image is packaged.
bash "$(dirname "$0")/cleanup.sh"

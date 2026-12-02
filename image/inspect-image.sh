#!/bin/bash
# Mounts the image read-only and shows /boot, the GRUB kernel line, fstab and the real UUIDs.
set -u
IMG=${1:-/home/cnr/os-build/out/os.img}
M=/tmp/os-inspect
mkdir -p "$M"
LOOP=$(losetup -P -r --find --show "$IMG")
sleep 1
mount -o ro,subvol=@ "${LOOP}p4" "$M"
echo "== /boot"; ls -la "$M/boot"
echo "== grub"; grep -m2 -E "^\s*linux" "$M/boot/grub/grub.cfg"
echo "== fstab"; grep -vE '^\s*(#|$)' "$M/etc/fstab"
echo "== real UUIDs"; blkid "${LOOP}p2" "${LOOP}p4"
umount "$M"
losetup -d "$LOOP"

#!/bin/bash
# Copies the files under rootfs/ (scripts, services) into the existing os.img without a full build.
# build-image.sh is required for package or partition changes.
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
IMG=${1:-/home/cnr/os-build/out/os.img}
M=/tmp/os-sync
mkdir -p "$M"
L=$(losetup -P --find --show "$IMG"); sleep 1
trap 'umount "$M" 2>/dev/null; losetup -d "$L"' EXIT
mount -o subvol=@ "${L}p4" "$M"
cp -r "$HERE/rootfs/." "$M/"
for f in "$HERE"/rootfs/usr/bin/* "$HERE"/rootfs/usr/lib/os/bin/*; do chmod 755 "$M/${f#"$HERE"/rootfs/}"; done
for f in "$HERE"/rootfs/etc/sudoers.d/*; do chown root:root "$M/${f#"$HERE"/rootfs/}"; chmod 440 "$M/${f#"$HERE"/rootfs/}"; done
sync
echo "rootfs copied to image: $IMG"

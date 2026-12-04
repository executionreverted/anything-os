#!/bin/bash
# Lists the systemd units enabled in the image and the OSDROP contents (logs only: nothing there is installed).
set -u
IMG=${1:-/home/cnr/os-build/out/os.img}
M=/tmp/os-units; D=/tmp/os-drop-ro
mkdir -p "$M" "$D"
L=$(losetup -P -r --find --show "$IMG"); sleep 1
mount -o ro,subvol=@ "${L}p4" "$M"
mount -o ro "${L}p3" "$D"
ls "$M/etc/systemd/system/multi-user.target.wants" "$M/etc/systemd/system/timers.target.wants"
ls -la "$M/home/cnr/.ssh"
ls -R "$D"
umount "$M" "$D"; losetup -d "$L"

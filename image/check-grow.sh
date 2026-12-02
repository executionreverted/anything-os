#!/bin/bash
# Verifies that partition 3 and btrfs on the test disk grew to the end of the disk.
set -u
TEST=/home/cnr/os-build/test.img
sgdisk -p "$TEST" | tail -4
L=$(losetup -P -r --find --show "$TEST"); sleep 1
mkdir -p /tmp/g
mount -o ro,subvol=@ "${L}p4" /tmp/g
btrfs filesystem show /tmp/g | grep -E "size|devid"
ls /tmp/g/var/lib/os-grow-root.done
umount /tmp/g; losetup -d "$L"

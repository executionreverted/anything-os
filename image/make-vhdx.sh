#!/bin/bash
# Converts os.img to a dynamic VHDX for Hyper-V.
set -euo pipefail
IMG=/home/cnr/os-build/out/os.img
DEST_DIR=/mnt/c/Users/Cnr/WSL/vm
mkdir -p "$DEST_DIR"
rm -f "$DEST_DIR/os-dev.vhdx"
qemu-img convert -p -f raw -O vhdx -o subformat=dynamic "$IMG" /home/cnr/os-build/out/os-dev.vhdx
cp /home/cnr/os-build/out/os-dev.vhdx "$DEST_DIR/os-dev.vhdx"
ls -la "$DEST_DIR"

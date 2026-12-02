#!/bin/bash
# Keeps a copy of the image running in the background in QEMU (no GPU, software rendering).
# SSH: localhost:2222 -> VM:22. To stop: run-qemu-dev.sh stop
set -u
WORK=/home/cnr/os-build
IMG=$WORK/out/os.img
TEST=$WORK/dev.img
LOG=$WORK/qemu-dev.log
K=$WORK/kboot
PIDF=$WORK/qemu-dev.pid

if [ "${1:-}" = stop ]; then
  [ -f "$PIDF" ] && kill "$(cat "$PIDF")" 2>/dev/null && echo "stopped"
  rm -f "$PIDF"; exit 0
fi

mkdir -p "$K" /tmp/os-k
LOOP=$(losetup -P -r --find --show "$IMG"); sleep 1
mount -o ro,subvol=@ "${LOOP}p4" /tmp/os-k
cp /tmp/os-k/boot/vmlinuz-linux /tmp/os-k/boot/initramfs-linux.img "$K/"
UUID=$(blkid -s UUID -o value "${LOOP}p4")
umount /tmp/os-k; losetup -d "$LOOP"

cp --sparse=always "$IMG" "$TEST"
truncate -s 12G "$TEST"
rm -f "$LOG"

nohup qemu-system-x86_64 \
  -machine q35 -m 4G -smp 4 -cpu max \
  -kernel "$K/vmlinuz-linux" -initrd "$K/initramfs-linux.img" \
  -append "root=UUID=$UUID rw rootflags=subvol=@ console=ttyS0,115200" \
  -device qemu-xhci,id=xhci \
  -drive if=none,id=usbstick,format=raw,file="$TEST" \
  -device usb-storage,bus=xhci.0,drive=usbstick,removable=on \
  -nic user,model=virtio-net-pci,hostfwd=tcp:127.0.0.1:2222-:22 \
  -vga std -display none -serial file:"$LOG" -monitor none >/dev/null 2>&1 &
echo $! > "$PIDF"

for i in $(seq 1 600); do
  sleep 2
  grep -qa "login:" "$LOG" 2>/dev/null && break
done
echo "== booted (${i}x2s), SSH: localhost:2222"

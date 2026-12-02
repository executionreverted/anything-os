#!/bin/bash
# Skips GRUB and passes the kernel directly (without quiet); the disk is still attached as USB.
# Tests the initramfs, root partition from USB, systemd services and the first-boot grow.
set -u
WORK=/home/cnr/os-build
IMG=$WORK/out/os.img
TEST=$WORK/test.img
LOG=$WORK/qemu-direct.log
K=$WORK/kboot
TIMEOUT=${1:-900}

mkdir -p "$K" /tmp/os-k
LOOP=$(losetup -P -r --find --show "$IMG"); sleep 1
mount -o ro,subvol=@ "${LOOP}p4" /tmp/os-k
cp /tmp/os-k/boot/vmlinuz-linux /tmp/os-k/boot/initramfs-linux.img "$K/"
UUID=$(blkid -s UUID -o value "${LOOP}p4")
umount /tmp/os-k; losetup -d "$LOOP"

cp --sparse=always "$IMG" "$TEST"
truncate -s 20G "$TEST"
rm -f "$LOG"

timeout "$TIMEOUT" qemu-system-x86_64 \
  -machine q35 -m 4G -smp 4 -cpu max \
  -kernel "$K/vmlinuz-linux" -initrd "$K/initramfs-linux.img" \
  -append "root=UUID=$UUID rw rootflags=subvol=@ console=ttyS0,115200 systemd.show_status=1" \
  -device qemu-xhci,id=xhci \
  -drive if=none,id=usbstick,format=raw,file="$TEST" \
  -device usb-storage,bus=xhci.0,drive=usbstick,removable=on \
  -nic user,model=virtio-net-pci \
  -display none -serial file:"$LOG" -monitor none &
QPID=$!

for i in $(seq 1 "$TIMEOUT"); do
  sleep 1
  if grep -qaE "login:|Kernel panic|emergency mode|You are in emergency" "$LOG" 2>/dev/null; then
    sleep 30
    break
  fi
  kill -0 $QPID 2>/dev/null || break
done
kill $QPID 2>/dev/null; wait $QPID 2>/dev/null
echo "== duration: ${i}s"
grep -aE "Linux version|Run /init|Found device|Mounted|Grow root|os-grow-root|resize|CHANGED|NOCHANGE|NetworkManager|Reached target|login:|Kernel panic|emergency|FAILED|Failed" "$LOG" | sed 's/\x1b\[[0-9;]*m//g' | tail -45

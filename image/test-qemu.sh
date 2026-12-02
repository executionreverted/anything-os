#!/bin/bash
# Boots a copy of the image in QEMU as a USB disk (UEFI) and records the serial console log.
# The copy is grown to 20 GB: the first-boot partition grow is tested as well.
set -u
WORK=/home/cnr/os-build
IMG=$WORK/out/os.img
TEST=$WORK/test.img
LOG=$WORK/qemu-serial.log
VARS=$WORK/OVMF_VARS.test.fd
TIMEOUT=${1:-600}

cp --sparse=always "$IMG" "$TEST"
truncate -s 20G "$TEST"
cp /usr/share/edk2/x64/OVMF_VARS.4m.fd "$VARS"
rm -f "$LOG"

timeout "$TIMEOUT" qemu-system-x86_64 \
  -machine q35 -m 4G -smp 4 -cpu max \
  -drive if=pflash,format=raw,readonly=on,file=/usr/share/edk2/x64/OVMF_CODE.4m.fd \
  -drive if=pflash,format=raw,file="$VARS" \
  -device qemu-xhci,id=xhci \
  -drive if=none,id=usbstick,format=raw,file="$TEST" \
  -device usb-storage,bus=xhci.0,drive=usbstick,removable=on \
  -nic user,model=virtio-net-pci \
  -display none -serial file:"$LOG" -monitor none &
QPID=$!

# Wait until a login prompt or a critical error is seen.
for i in $(seq 1 "$TIMEOUT"); do
  sleep 1
  if grep -qE "login:|Kernel panic|emergency mode|Failed to mount" "$LOG" 2>/dev/null; then
    sleep 20   # give the services (grow-root etc.) a chance to finish
    break
  fi
  kill -0 $QPID 2>/dev/null || break
done
kill $QPID 2>/dev/null; wait $QPID 2>/dev/null
echo "== duration: ${i}s"
grep -aE "GRUB|Linux version|Reached target|os-grow-root|Grow root|login:|Kernel panic|emergency|Failed|FAILED|resize|growpart|CHANGED|NOCHANGE" "$LOG" | tail -40

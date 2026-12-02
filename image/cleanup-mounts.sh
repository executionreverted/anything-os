#!/bin/bash
# Cleans up mounts and loop devices left over from an image build.
MNT=/home/cnr/os-build/mnt
# Kill processes holding the mounted filesystem (usually pacstrap's gpg-agent).
for p in $(fuser -m "$MNT" 2>/dev/null); do
  [ "$p" != "$$" ] && kill "$p" 2>/dev/null
done
sleep 1
for _ in 1 2 3; do umount -R "$MNT" 2>/dev/null; done
for l in $(losetup -a | grep os-build | cut -d: -f1); do losetup -d "$l"; done
echo "loop: $(losetup -a | grep -c os-build), mount: $(grep -c os-build /proc/mounts)"

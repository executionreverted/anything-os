# Grows the root partition and btrfs to fill the (resized) disk, then shows the result.
sudo -n bash /usr/lib/os/bin/os-grow-root 2>&1 | tail -6
lsblk -o NAME,SIZE /dev/sda
df -h / | tail -1

# Shows the disk layout and free space (read-only).
lsblk -b -o NAME,SIZE,TYPE,FSTYPE,MOUNTPOINTS /dev/sda
sudo -n sfdisk -F /dev/sda 2>/dev/null | head -5
df -h / | tail -1
cat /usr/local/sbin/os-grow-root 2>/dev/null | head -40

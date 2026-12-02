# Sets the VM screen resolution via a kernel parameter and reboots. Usage: bash remote-set-resolution.sh 1920x1080
RES=${1:-1920x1080}
sudo sed -i -E "s/ video=[^ \"]*//; s/^(GRUB_CMDLINE_LINUX_DEFAULT=\"[^\"]*)\"/\1 video=Virtual-1:${RES}\"/" /etc/default/grub
grep '^GRUB_CMDLINE_LINUX_DEFAULT' /etc/default/grub
sudo grub-mkconfig -o /boot/grub/grub.cfg >/dev/null 2>&1 && echo "grub.cfg updated"
sudo systemctl reboot

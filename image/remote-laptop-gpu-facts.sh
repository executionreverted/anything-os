#!/bin/bash
sudo lsinitcpio -a /boot/initramfs-linux.img 2>/dev/null | grep -E '^\s+(nvidia|nouveau|i915|xe|amdgpu|nova|simpledrm|hyperv_drm)' 
tmp=$(mktemp -d); cd $tmp && sudo lsinitcpio -x /boot/initramfs-linux.img >/dev/null 2>&1 && sudo du -sh usr/lib/firmware/nvidia/* 2>/dev/null | sort -h | tail -5; ls usr/lib/firmware/nvidia | head -50 | tr '\n' ' '; cd /; sudo rm -rf $tmp
echo; sudo lsinitcpio -a /boot/initramfs-linux.img 2>/dev/null | sed -n '/Early/,+3p'
pacman -Qo /usr/lib/firmware/nvidia/620.73.04 2>&1 | head -2
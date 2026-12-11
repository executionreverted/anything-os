#!/bin/bash
# Builds a portable Arch USB image (run as root inside WSL Arch).
# Result: $OUT/os.img (8 GB, GPT):
#   p1 biosboot (1M)  p2 EFI (512M)  p3 OSDROP FAT32 (2G, visible from Windows)  p4 btrfs root
# Write to USB with Rufus, or convert to VHDX and open in Hyper-V.
# On first boot the root partition grows to fill the whole disk.
#
# Two modes:
#   build-image.sh            development image (default): the dev SSH key in authorized_keys, sshd on and
#                             SSH open in the firewall, the pacman cache kept, user cnr, and the owner's
#                             region (Europe/Istanbul, Turkish keyboard and console keymap).
#   build-image.sh --dist     (or DIST=1) the image people download: no key, no authorized_keys, sshd off,
#                             firewall closed, no package cache, empty logs and journal, a reset machine-id
#                             and pacman keyring (both made on the first boot), user $OS_USER (default
#                             "user"), written to $OUT/os-dist.img. First-boot setup (onboarding in the
#                             shell, root growing) is the same as in the dev image. Region: UTC, the us
#                             keyboard and console keymap, en_US.UTF-8; first-run setup asks for the
#                             language, keyboard layout and time zone and applies them (os-settings region).
#   OS_TIMEZONE, OS_KEYMAP (console) and OS_XKB_LAYOUT override the region of either mode.
#   For CI: OS_WORK (build folder) and OS_BIN_DIR (the release binaries) replace the developer paths.
set -euo pipefail

DIST=${DIST:-0}
for a in "$@"; do
  case $a in
    --dist) DIST=1 ;;
    *) echo "usage: build-image.sh [--dist]"; exit 2 ;;
  esac
done

WORK=${OS_WORK:-/home/cnr/os-build}
OUT=$WORK/out
IMG=$OUT/os.img
MNT=$WORK/mnt
SIZE=12G
SHELL_BIN=${OS_BIN_DIR:-/home/cnr/os-proto/target-linux/release}/os-shell   # produced by build-shell-linux.sh
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
USERNAME=cnr
HOSTNAME=os-proto
DEV_KEY=${OS_DEV_KEY:-/home/cnr/.ssh/os_dev}   # only $DEV_KEY.pub is read (OS_DEV_KEY: another key's path)
if [ "$DIST" = 1 ]; then
  IMG=$OUT/os-dist.img
  USERNAME=${OS_USER:-user}
  HOSTNAME=${OS_HOSTNAME:-os}
  DEV_KEY=""
fi
case $USERNAME in ''|*[!a-z0-9_-]*|[!a-z_]*) echo "bad user name: $USERNAME"; exit 1 ;; esac
# Region. The image people download starts global and English; the development image keeps the owner's.
if [ "$DIST" = 1 ]; then
  TIMEZONE=${OS_TIMEZONE:-UTC} KEYMAP=${OS_KEYMAP:-us} XKB_LAYOUT=${OS_XKB_LAYOUT:-us}
else
  TIMEZONE=${OS_TIMEZONE:-Europe/Istanbul} KEYMAP=${OS_KEYMAP:-trq} XKB_LAYOUT=${OS_XKB_LAYOUT:-tr}
fi
case $TIMEZONE in ''|*[!A-Za-z0-9/_+-]*|/*|*..*) echo "bad time zone: $TIMEZONE"; exit 1 ;; esac
case $KEYMAP in ''|*[!A-Za-z0-9._-]*) echo "bad console keymap: $KEYMAP"; exit 1 ;; esac
case $XKB_LAYOUT in ''|*[!a-z0-9,_-]*) echo "bad keyboard layout: $XKB_LAYOUT"; exit 1 ;; esac

[ "$(id -u)" = 0 ] || { echo "run as root"; exit 1; }
[ -x "$SHELL_BIN" ] || { echo "shell binary missing: $SHELL_BIN"; exit 1; }
KIT="$SCRIPT_DIR/../tools/showcase"   # the showcase kit the OSDROP partition carries
for f in SCRIPT.md prep.sh record.sh; do [ -f "$KIT/$f" ] || { echo "showcase kit file missing: $KIT/$f"; exit 1; }; done

# Development SSH key (stays only in WSL; only the .pub goes into the image).
if [ "$DIST" != 1 ] && [ ! -f "$DEV_KEY.pub" ]; then
  sudo -u cnr mkdir -p /home/cnr/.ssh
  sudo -u cnr ssh-keygen -q -t ed25519 -N "" -C "os-dev" -f "$DEV_KEY"
fi

cleanup() {
  set +e
  # The gpg-agent started by pacstrap -K keeps the mount busy; kill it first.
  for p in $(fuser -m "$MNT" 2>/dev/null); do kill "$p" 2>/dev/null; done
  sleep 1
  sync
  umount -R "$MNT" 2>/dev/null
  [ -n "${LOOP:-}" ] && losetup -d "$LOOP" 2>/dev/null
  if grep -q " $MNT" /proc/mounts; then
    echo "WARNING: $MNT is still mounted, image was not closed cleanly!"
    exit 1
  fi
}
trap cleanup EXIT

mkdir -p "$OUT" "$MNT"
if grep -q " $MNT" /proc/mounts || losetup -a | grep -q os-build; then
  echo "Mount left over from a previous build; run cleanup-mounts.sh first."; exit 1
fi
rm -f "$IMG"
truncate -s "$SIZE" "$IMG"

echo "== partitioning"
sgdisk -Z "$IMG" >/dev/null
sgdisk -n1:0:+1M   -t1:ef02 -c1:biosboot \
       -n2:0:+512M -t2:ef00 -c2:EFI \
       -n3:0:+2G   -t3:0700 -c3:OSDROP \
       -n4:0:0     -t4:8300 -c4:OSROOT "$IMG" >/dev/null

LOOP=$(losetup -P --find --show "$IMG")
sleep 1
P2=${LOOP}p2; P3=${LOOP}p3; P4=${LOOP}p4
ls "$P2" "$P3" "$P4" >/dev/null

mkfs.fat -F32 -n EFI "$P2" >/dev/null
mkfs.fat -F32 -n OSDROP "$P3" >/dev/null
# block-group-tree: WSL's 5.15 kernel cannot mount this feature.
mkfs.btrfs -f -L OSROOT -O ^block-group-tree "$P4" >/dev/null

echo "== btrfs subvolumes"
mount "$P4" "$MNT"
btrfs subvolume create "$MNT/@" >/dev/null
btrfs subvolume create "$MNT/@home" >/dev/null
btrfs subvolume create "$MNT/@snapshots" >/dev/null
umount "$MNT"
# btrfs mount options for the running system (fstab below):
# - compress=zstd:3: the USB stick, not the CPU, is the bottleneck. zstd:3 still compresses at
#   several hundred MB/s across cores (far above a stick's 10-40 MB/s writes) and writes fewer bytes
#   than zstd:1; decompression speed does not depend on the level.
# - noatime: reading a file never turns into a metadata write.
# - commit=60: one transaction every 60 s instead of 30 s, so small writes are batched. Data that
#   was not fsync'ed can be lost for up to ~60 s after a power cut or a pulled stick (programs
#   that fsync, such as databases and Firefox, are not affected).
# - no "ssd" and no "discard": the kernel picks the allocator from the device and turns on
#   discard=async by itself when the device supports TRIM (batched in the background, no discard
#   storms); sticks without TRIM simply get none.
OPTS=noatime,compress=zstd:3,commit=60
# The image is written once, so it is compressed harder: zstd:9 makes the image smaller and every
# later read from the stick shorter, at no runtime cost (decompression is as fast as for zstd:3).
# Files keep the compression they were written with until they are rewritten.
BUILD_OPTS=noatime,compress=zstd:9
mount -o "$BUILD_OPTS,subvol=@" "$P4" "$MNT"
mkdir -p "$MNT/home" "$MNT/.snapshots" "$MNT/boot/efi" "$MNT/mnt/drop"
mount -o "$BUILD_OPTS,subvol=@home" "$P4" "$MNT/home"
mount -o "$BUILD_OPTS,subvol=@snapshots" "$P4" "$MNT/.snapshots"
mount "$P2" "$MNT/boot/efi"

echo "== pacstrap (takes a few minutes)"
# Dist: packages download into the build host's cache (-c), so ~1.5 GB of .pkg.tar.zst files never reach
# the image (deleting them later would leave their blocks behind, and they do not compress).
# tree-sitter-cli and gcc: Neovim's LazyVim compiles its treesitter parsers with them (the build below, and a
# user's new languages later).
PACSTRAP_OPTS=(-K)
[ "$DIST" = 1 ] && PACSTRAP_OPTS+=(-c)
pacstrap "${PACSTRAP_OPTS[@]}" "$MNT" \
  base linux linux-firmware intel-ucode amd-ucode \
  btrfs-progs dosfstools gptfdisk cloud-guest-utils \
  grub efibootmgr \
  networkmanager wireless-regdb openssh rsync sudo nano less man-db pciutils usbutils jq \
  mesa vulkan-intel vulkan-radeon vulkan-swrast vulkan-icd-loader vulkan-tools \
  intel-media-driver libva-intel-driver \
  nvidia-open nvidia-utils nvidia-prime hyperv \
  cage wlr-randr wayland libxkbcommon libxkbcommon-x11 fontconfig noto-fonts ttf-dejavu ttf-jetbrains-mono inter-font \
  firefox xdg-utils nodejs npm git github-cli ripgrep \
  imv mpv zathura zathura-pdf-poppler mousepad wl-clipboard slurp unzip 7zip librsvg \
  poppler ffmpeg yt-dlp udisks2 \
  zram-generator \
  hyprlock hypridle libnotify fastfetch adw-gtk-theme adwaita-icon-theme adwaita-cursors \
  hyprland grim pipewire pipewire-pulse wireplumber bluez bluez-utils fuzzel playerctl noto-fonts-cjk noto-fonts-emoji \
  pipewire-alsa alsa-ucm-conf alsa-utils sof-firmware rtkit brightnessctl pacman-contrib power-profiles-daemon upower \
  wf-recorder wtype xdg-user-dirs \
  xdg-desktop-portal-hyprland xdg-desktop-portal-gtk hyprpolkitagent gnome-keyring hyprsunset \
  snapper snap-pac ufw btop neovim tree-sitter-cli gcc ttf-jetbrains-mono-nerd qt6ct \
  obsidian gimp \
  fzf zoxide eza fd bat tealdeer starship lazygit mise uv \
  cups cups-pdf \
  fcitx5 fcitx5-gtk fcitx5-qt fcitx5-configtool fcitx5-mozc fcitx5-chinese-addons fcitx5-hangul \
  hyprpicker tesseract tesseract-data-eng tesseract-data-tur zbar gpu-screen-recorder \
  opencode openai-codex ollama ollama-vulkan \
  vdirsyncer khal libsecret \
  >/dev/null

# genfstab writes /dev/loopXpY instead of UUIDs because WSL has no udev; write fstab by hand with UUIDs.
ROOT_UUID=$(blkid -s UUID -o value "$P4")
EFI_UUID=$(blkid -s UUID -o value "$P2")
DROP_UUID=$(blkid -s UUID -o value "$P3")
cat > "$MNT/etc/fstab" <<FSTAB
# <device>                                 <mount>       <type> <options>                             <dump> <pass>
UUID=$ROOT_UUID  /             btrfs  $OPTS,subvol=@           0 0
UUID=$ROOT_UUID  /home         btrfs  $OPTS,subvol=@home       0 0
UUID=$ROOT_UUID  /.snapshots   btrfs  $OPTS,subvol=@snapshots  0 0
UUID=$EFI_UUID                             /boot/efi     vfat   umask=0077                            0 2
UUID=$DROP_UUID                            /mnt/drop     vfat   uid=1000,gid=1000,umask=0022,nofail   0 0
FSTAB
cat "$MNT/etc/fstab"

echo "== shell binary"
install -m 755 "$SHELL_BIN" "$MNT/usr/bin/os-shell"
install -m 755 "$(dirname "$SHELL_BIN")/os-mcp" "$MNT/usr/bin/os-mcp"
# os-stt: on-device dictation. Its speech models are not part of the image (Settings > Sound downloads one).
for app in os-bay os-term os-files os-settings os-agents os-scroll os-note os-ws os-sound os-backdrop os-proof os-update os-stt os-bell os-view os-monitor os-disk os-snap os-models os-cut; do
  [ -f "$(dirname "$SHELL_BIN")/$app" ] && install -m 755 "$(dirname "$SHELL_BIN")/$app" "$MNT/usr/bin/$app"
done
# The calendar sync helper: its user timer (os-calendar-sync.timer, enabled by Settings once an account is
# connected) and vdirsyncer's password fetch run it; never on PATH.
if [ -f "$(dirname "$SHELL_BIN")/os-calendar-sync" ]; then
  install -D -m 755 "$(dirname "$SHELL_BIN")/os-calendar-sync" "$MNT/usr/lib/os/bin/os-calendar-sync"
fi
# The password helper (Settings › User and setup run it through sudo -n; /etc/sudoers.d/20-os-passwd).
install -D -m 755 "$(dirname "$SHELL_BIN")/os-passwd" "$MNT/usr/lib/os/bin/os-passwd"

echo "== configuration files"
cp -r --no-preserve=mode,ownership "$SCRIPT_DIR/rootfs/." "$MNT/"
# WSL's drvfs reports every file as 777; give rootfs files sane modes: dirs 755, files 644, scripts 755.
( cd "$SCRIPT_DIR/rootfs" && find . -type d ) | while read -r d; do chmod 755 "$MNT/$d"; done
( cd "$SCRIPT_DIR/rootfs" && find . -type f ) | while read -r f; do chmod 644 "$MNT/$f"; done
# Only the OS's own programs: never a blanket chmod over /usr/bin (it would strip sudo's and su's setuid bits).
for f in "$SCRIPT_DIR"/rootfs/usr/bin/* "$SCRIPT_DIR"/rootfs/usr/lib/os/bin/*; do chmod 755 "$MNT/${f#"$SCRIPT_DIR"/rootfs/}"; done
# sudo reads only root-owned drop-ins it can trust: 0440, like the one written below.
for f in "$SCRIPT_DIR"/rootfs/etc/sudoers.d/*; do chmod 440 "$MNT/${f#"$SCRIPT_DIR"/rootfs/}"; done
# The shipped colour themes came with the rootfs (/usr/share/os/themes: Settings lists them, os-theme and
# every app read them; the user's own go in ~/.config/os/themes).
for t in paper graphite signal; do test -f "$MNT/usr/share/os/themes/$t/theme.toml"; done
# The image marker came with the rootfs too (/etc/os/image): only with it do os-theme and the session write
# system files (GRUB theme, fonts, Firefox policies, icons). The os-desktop package never ships it.
test -f "$MNT/etc/os/image"
# tty1 logs this image's user in (the rootfs file names the dev user).
sed -i "s/--autologin cnr /--autologin $USERNAME /" "$MNT/etc/systemd/system/getty@tty1.service.d/autologin.conf"
grep -q -- "--autologin $USERNAME " "$MNT/etc/systemd/system/getty@tty1.service.d/autologin.conf"

# Dev: sshd runs and the firewall lets SSH in. Dist: neither (Settings › Network can open it later).
if [ "$DIST" = 1 ]; then
  SSHD="" FIREWALL_SSH="" FIRST_BOOT_UNITS="os-pacman-keyring.service"
else
  SSHD=sshd FIREWALL_SSH=--ssh FIRST_BOOT_UNITS=""
fi

echo "== setup inside chroot"
arch-chroot "$MNT" /bin/bash -e <<EOF
test -f /usr/share/zoneinfo/$TIMEZONE
ln -sf /usr/share/zoneinfo/$TIMEZONE /etc/localtime
# English by default; Turkish generated too, so choosing it in setup also switches the system locale.
sed -i 's/^#en_US.UTF-8/en_US.UTF-8/; s/^#tr_TR.UTF-8/tr_TR.UTF-8/' /etc/locale.gen
locale-gen >/dev/null
echo LANG=en_US.UTF-8 > /etc/locale.conf
echo KEYMAP=$KEYMAP > /etc/vconsole.conf
# The X11/Wayland layout as localectl keeps it (os-session and hyprland.lua start from it until setup or
# Settings picks one).
mkdir -p /etc/X11/xorg.conf.d
printf '%s\n' 'Section "InputClass"' '        Identifier "system-keyboard"' '        MatchIsKeyboard "on"' \
  '        Option "XkbLayout" "$XKB_LAYOUT"' 'EndSection' > /etc/X11/xorg.conf.d/00-keyboard.conf
echo $HOSTNAME > /etc/hostname

useradd -m -G wheel,video,input,audio -s /bin/bash $USERNAME
passwd -l root >/dev/null
echo '%wheel ALL=(ALL:ALL) NOPASSWD: ALL' > /etc/sudoers.d/10-wheel
chmod 440 /etc/sudoers.d/10-wheel
# The rootfs drop-ins (20-os-passwd: the password helper alone, for when 10-wheel goes) must parse.
visudo -cq
cp /etc/skel-os/.bash_profile /home/$USERNAME/.bash_profile
chown $USERNAME:$USERNAME /home/$USERNAME/.bash_profile

# Our GSettings defaults (the text editor's header and style: 90_os-mousepad.gschema.override).
glib-compile-schemas /usr/share/glib-2.0/schemas

# Device-independent hooks (no autodetect, no kms) come from /etc/mkinitcpio.conf.d/os.conf.
mkinitcpio -P >/dev/null 2>&1 || mkinitcpio -P

systemctl enable bluetooth power-profiles-daemon NetworkManager systemd-timesyncd $SSHD hv_kvp_daemon \
  os-grow-root.service os-health.timer os-health-final.service snapper-cleanup.timer os-update-boot.service \
  os-preload.service os-preload-learn.timer $FIRST_BOOT_UNITS >/dev/null 2>&1
# OS releases: the daily check (os-update, Settings › Updates; installing always waits for the user).
systemctl --global enable os-update-check.timer >/dev/null 2>&1
# SSH agent for every user (gnome-keyring-daemon.socket is enabled globally by its package).
systemctl --global enable gcr-ssh-agent.socket >/dev/null 2>&1
# Printing: cupsd starts when something talks to it (cups.socket); no printer is configured here.
systemctl enable cups.socket >/dev/null 2>&1
# Local models: the Ollama API on 127.0.0.1:11434 from boot (idle it holds no model); os-models manages it.
systemctl enable ollama.service >/dev/null 2>&1
# Claude Code is not in the Arch repositories (OpenCode and Codex are: opencode, openai-codex, in the list
# above), so it comes from npm into the system prefix: /usr/bin/claude, /usr/lib/node_modules. No login or key.
npm install -g --prefix /usr --no-fund --no-audit --allow-scripts=@anthropic-ai/claude-code @anthropic-ai/claude-code >/dev/null
test -x /usr/bin/claude
npm cache clean --force >/dev/null 2>&1
rm -rf /root/.npm
# Snapshots of / before and after every pacman transaction (snap-pac); config: /etc/snapper/configs/root.
sed -i 's/^SNAPPER_CONFIGS=.*/SNAPPER_CONFIGS="root"/' /etc/conf.d/snapper
# Firewall: deny incoming, allow outgoing. In the development image (the dev key is installed and sshd
# runs) SSH stays reachable; Settings › Network can close it. The dist image keeps it closed.
/usr/lib/os/bin/os-firewall setup $FIREWALL_SSH >/dev/null
# The rootfs copy made every directory 755; polkit's rules directory belongs to its daemon.
chown root:polkitd /etc/polkit-1/rules.d && chmod 750 /etc/polkit-1/rules.d

sed -i 's/^GRUB_CMDLINE_LINUX_DEFAULT=.*/GRUB_CMDLINE_LINUX_DEFAULT="loglevel=3 quiet"/' /etc/default/grub
sed -i 's/^GRUB_CMDLINE_LINUX=.*/GRUB_CMDLINE_LINUX="console=ttyS0,115200 console=tty0"/' /etc/default/grub
sed -i 's/^#\?GRUB_TERMINAL_INPUT=.*/GRUB_TERMINAL_INPUT="console serial"/' /etc/default/grub
sed -i 's/^#\?GRUB_TERMINAL_OUTPUT=.*/GRUB_TERMINAL_OUTPUT="gfxterm serial"/' /etc/default/grub
echo 'GRUB_SERIAL_COMMAND="serial --speed=115200"' >> /etc/default/grub
sed -i 's/^GRUB_TIMEOUT=.*/GRUB_TIMEOUT=3/' /etc/default/grub

# UEFI: removable-media path (/EFI/BOOT/BOOTX64.EFI), does not write to NVRAM.
grub-install --target=x86_64-efi --efi-directory=/boot/efi --boot-directory=/boot --removable --no-nvram
# For old BIOS machines.
grub-install --target=i386-pc --boot-directory=/boot $LOOP
grub-mkconfig -o /boot/grub/grub.cfg >/dev/null 2>&1
grep -c menuentry /boot/grub/grub.cfg
EOF

echo "== Neovim plugins (LazyVim, so the first start needs no download)"
# The default config (/usr/share/os/nvim) installs its plugins here, in a throwaway home inside the image;
# they go to /usr/share/os/nvim/lazy and the compiled treesitter parsers to /usr/share/os/nvim/site, which
# the config copies into a user's data folder on its first start (lua/config/lazy.lua). Best effort: without
# them the first start downloads the plugins instead.
arch-chroot "$MNT" /bin/bash <<'EOF' || echo "warning: Neovim plugins not prefetched (the first start downloads them)"
set -eu
B=/var/tmp/os-nvim-build
rm -rf /var/tmp/os-nvim-build /usr/share/os/nvim/lazy /usr/share/os/nvim/site /usr/share/os/nvim/lazy-lock.json
mkdir -p "$B/config" "$B/data" "$B/state" "$B/cache"
cp -R /usr/share/os/nvim "$B/config/nvim"
export HOME=$B XDG_CONFIG_HOME=$B/config XDG_DATA_HOME=$B/data XDG_STATE_HOME=$B/state XDG_CACHE_HOME=$B/cache
export OS_NVIM_SHARE=/nonexistent OS_THEME_RESOLVE=/nonexistent
bash /usr/bin/os-theme render nvim >/dev/null
timeout 1200 nvim --headless "+Lazy! sync" +qa || true
# The parsers: loading nvim-treesitter starts LazyVim's own install of them; wait until all are there.
cat > "$B/parsers.lua" <<'LUA'
require("lazy").load({ plugins = { "nvim-treesitter" } })
local want = LazyVim.opts("nvim-treesitter").ensure_installed or {}
local TS = require("nvim-treesitter")
vim.wait(900000, function()
  local have = {}
  for _, lang in ipairs(TS.get_installed()) do have[lang] = true end
  for _, lang in ipairs(want) do if not have[lang] then return false end end
  return true
end, 2000)
LUA
timeout 1200 nvim --headless -c "luafile $B/parsers.lua" +qa || true
test -d "$B/data/nvim/lazy/lazy.nvim/.git" && test -d "$B/data/nvim/lazy/LazyVim/.git"
mv "$B/data/nvim/lazy" /usr/share/os/nvim/lazy
if [ -d "$B/data/nvim/site/parser" ]; then mv "$B/data/nvim/site" /usr/share/os/nvim/site; fi
cp "$B/config/nvim/lazy-lock.json" /usr/share/os/nvim/lazy-lock.json
rm -rf /var/tmp/os-nvim-build
echo "plugins: $(ls /usr/share/os/nvim/lazy | wc -l), parsers: $(ls /usr/share/os/nvim/site/parser 2>/dev/null | wc -l), $(du -sh /usr/share/os/nvim | cut -f1)"
EOF

if [ "$DIST" != 1 ]; then
  echo "== SSH key"
  install -d -m 700 -o 1000 -g 1000 "$MNT/home/$USERNAME/.ssh"
  install -m 600 -o 1000 -g 1000 "$DEV_KEY.pub" "$MNT/home/$USERNAME/.ssh/authorized_keys"
else
  echo "== dist: nothing of this build stays in the image"
  # Every path below is inside the chroot, so nothing outside the image can be touched.
  arch-chroot "$MNT" /bin/bash -e <<'EOF'
# No key, no authorized_keys, sshd off (it was never enabled; make sure).
rm -f /home/*/.ssh/authorized_keys /root/.ssh/authorized_keys
systemctl disable sshd.service >/dev/null 2>&1 || true
# Host keys are made by sshdgenkeys on the machine; none may be shared by every download.
rm -f /etc/ssh/ssh_host_*
# The pacman keyring pacstrap -K made holds a private master key: every copy of the image would share
# it. os-pacman-keyring.service makes a fresh one on the first boot.
rm -rf /etc/pacman.d/gnupg
# Package cache (pacstrap -c kept it on the host; whatever got here goes) and the sync databases.
pacman -Scc --noconfirm >/dev/null 2>&1 || true
rm -rf /var/cache/pacman/pkg/* /var/lib/pacman/sync/*
# Logs and journal empty; the machine gets its own id at the first boot (systemd: "uninitialized").
find /var/log -type f -delete
rm -rf /var/log/journal/*
echo uninitialized > /etc/machine-id
rm -f /var/lib/dbus/machine-id /var/lib/systemd/random-seed /var/lib/systemd/credential.secret
rm -f /root/.bash_history /home/*/.bash_history
rm -rf /tmp/* /var/tmp/*
EOF
  test ! -e "$MNT/home/$USERNAME/.ssh/authorized_keys"
  test ! -e "$MNT/etc/systemd/system/multi-user.target.wants/sshd.service"
  # Freed blocks go back to the image file as holes (zeros), so the compressed image stays small.
  fstrim -v "$MNT" || echo "fstrim failed: the compressed image will be larger"
  fstrim -v "$MNT/boot/efi" 2>/dev/null || true
fi

echo "== OSDROP initial contents"
mkdir -p /tmp/osdrop && mount "$P3" /tmp/osdrop
mkdir -p /tmp/osdrop/logs
cp "$SCRIPT_DIR/drop-README.txt" /tmp/osdrop/README.txt
# The showcase (promo video) kit. FAT keeps no exec bit (the fstab umask shows every file as 755), so the
# README and SCRIPT.md say to run the scripts with bash. Both images (dev and --dist) get it.
mkdir -p /tmp/osdrop/showcase-kit
cp "$KIT/SCRIPT.md" "$KIT/prep.sh" "$KIT/record.sh" /tmp/osdrop/showcase-kit/
umount /tmp/osdrop

echo "== shell dependencies"
arch-chroot "$MNT" ldd /usr/bin/os-shell | grep "not found" || echo "all libraries present"

du -sh --apparent-size "$MNT" 2>/dev/null | tail -1
# How well the root compressed (compsize is optional on the build host).
command -v compsize >/dev/null && compsize -x "$MNT" 2>/dev/null | head -3
echo "== done: $IMG"

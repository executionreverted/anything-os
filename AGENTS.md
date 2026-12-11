# Installing the OS on an existing Arch Linux system

If you are working on this repository's code rather than installing the OS, this file does not apply.

This guide is for a coding agent running on someone's **existing Arch Linux install** (or an Arch
derivative). Follow it to put the OS (its shell, apps, look and Hyprland session) on top of that system:
back up first, install only the packages the OS needs, add a login session, and leave everything else alone.

The bootable image remains the recommended way to run the OS. This install is EXPERIMENTAL: tell the user
so before step 1, and stop if they rely on this machine and have no other backup.

## Safety rules (read before anything else)

1. Never `rm -rf` a path held in a variable or built from one. Restores move files aside; they do not delete.
2. Touch only the files listed in step 2. If a step would change anything else, stop and ask.
3. Ask before every `sudo` step that changes `/etc`, `/usr`, `/boot`, services or packages. Show the exact
   commands first. Reading with `sudo` (for the backup) still needs one "yes" for the whole backup.
4. Never print, log or copy secrets: `~/.config/os/secrets.env`, keyrings, SSH keys, tokens. Do not `cat`
   them, do not put them in the manifest, do not pass them on a command line.
5. Never remove the user's packages, display manager, network setup or login setup.
6. Never install to `/usr/local`. Programs go to `/usr/bin`, root helpers to `/usr/lib/os/bin`, data to
   `/usr/share/os` (`proto/prefix.rs`, `image/check-prefix.sh`).
7. Never apply the image's `%wheel ALL=(ALL:ALL) NOPASSWD: ALL`, its tty autologin, its passwordless polkit
   rules (`image/rootfs/etc/polkit-1/rules.d/`) or any SSH key. Only the narrow sudoers drop-in
   `image/rootfs/etc/sudoers.d/20-os-passwd` is installed.
8. No partial upgrades: never `pacman -Sy <pkg>`. Full upgrade (`pacman -Syu`) first, then `pacman -S --needed`.
9. If a check fails or an output surprises you, stop and report to the user instead of improvising.

All paths below are relative to the root of this repository unless they start with `/` or `~`.

## 1. Check the machine (read-only)

Run these and collect the answers. Nothing here changes the system.

```bash
. /etc/os-release; echo "id=$ID like=${ID_LIKE:-} name=$PRETTY_NAME"   # need id=arch or "arch" in like
uname -m                                                             # need x86_64
df -h / /home "$HOME" /var/cache/pacman/pkg                         # see the disk note below
pacman -Q hyprland 2>/dev/null || echo "hyprland: not installed"
pacman -Si hyprland 2>/dev/null | sed -n 's/^Version *: //p'        # version in the repositories
command -v Hyprland >/dev/null && Hyprland --version | head -n 1
for d in /sys/bus/pci/devices/*; do case $(cat "$d/class") in 0x03*)
  echo "gpu $(cat "$d/vendor"):$(cat "$d/device") driver=$(basename "$(readlink "$d/driver" 2>/dev/null)")";; esac; done
command -v lspci >/dev/null && lspci -nnk | grep -EA3 'VGA|3D|Display'
readlink -f /etc/systemd/system/display-manager.service 2>/dev/null || echo "no display manager"
ls /usr/share/wayland-sessions /usr/share/xsessions 2>/dev/null
echo "session=${XDG_SESSION_TYPE:-none} desktop=${XDG_CURRENT_DESKTOP:-none}"
findmnt -no FSTYPE /                                                 # btrfs?
command -v snapper >/dev/null && sudo -n snapper list-configs 2>/dev/null
id -nG                                                               # wheel needed for Settings › User
command -v yay paru 2>/dev/null                                      # AUR helper, if any
sudo -k; sudo -n true 2>/dev/null && echo "PASSWORDLESS SUDO" || echo "sudo asks for a password"
```

Interpret:

- **Distribution**: anything that is not Arch or `ID_LIKE` containing `arch`, or not `x86_64`: stop.
- **Disk**: building needs about 15 GB free where the clone lives (the Rust build folder), plus about
  3 GB in `/var/cache/pacman/pkg` and `/usr`. Less than that: stop and tell the user.
- **Hyprland**: the session's config (`image/rootfs/etc/os/hypr/hyprland.lua`) is the Lua format of
  Hyprland **0.57 or newer**. Check with `vercmp "$(pacman -Q hyprland | cut -d' ' -f2)" 0.57` (negative
  = too old). If the repository version (`pacman -Si`) is also older than 0.57, stop: the OS cannot run yet.
  A `hyprland-git` or other replacement package: report its version and ask before going on.
- **GPU** vendor ids: `0x8086` Intel, `0x1002` AMD, `0x10de` NVIDIA. For NVIDIA:
  - the driver must be `nvidia` (open kernel modules, Turing / GTX 16xx / RTX 20xx and newer). With
    `nouveau` or no driver, offer `nvidia-open` (stock `linux` kernel) or `nvidia-open-dkms` plus the
    kernel's headers (other kernels), and `nvidia-utils`. Older cards: nvidia-open does not support them;
    tell the user the session will fall back to software rendering. Never install legacy drivers unasked.
  - `cat /sys/module/nvidia_drm/parameters/modeset` should print `Y` (the driver's default).
  - The NVIDIA environment (`__GLX_VENDOR_LIBRARY_NAME`, `LIBVA_DRIVER_NAME`, `AQ_DRM_DEVICES`, hybrid
    laptop handling) is set by `/usr/bin/os-session` at every start (`detect_gpus` in
    `image/rootfs/usr/bin/os-session`); nothing to add to a config. Check it later with `os-session gpu`.
- **Display manager**: note which one (sddm, gdm, lightdm, greetd, ly, ...) or none (text login).
- **Passwordless sudo**: note it for the summary. It changes nothing for this install: the session's theme
  step (`os-theme auto`, run by `os-desktop-session`) writes system files (`/etc/fonts/local.conf`, Firefox
  policies, `/usr/share/icons/OS-Mono`, the GRUB theme, `grub.cfg`) only on the OS image, which carries
  `/etc/os/image`. Neither route here installs that file; never create it on this machine.
- **btrfs + snapper** with a `root` config: offer a snapshot now (ask first):
  `sudo snapper -c root create --description "before os-desktop"`.

**Stop and ask.** Show the user a short summary (distribution, free space, Hyprland installed/repository
version, GPU and driver, display manager, btrfs/snapper, wheel, passwordless sudo, AUR helper) and the plan:
backup, package tier, install route (a) or (b), session type. Continue only after a clear "yes".

## 2. Back up

Everything the install or the session may change is copied to `~/os-backup-<date>/`, with
`MANIFEST.tsv` (`home|sys <TAB> saved|absent <TAB> path`). "absent" records a path that did not exist, so
the restore knows the OS created it. Run as the user, in one shell:

```bash
set -eu
umask 077
B="$HOME/os-backup-$(date +%Y%m%d-%H%M%S)"
mkdir -p "$B/home" "$B/system"
M="$B/MANIFEST.tsv"; : > "$M"
cd "$HOME"
save_home() { # a path relative to ~
  if [ -e "$1" ] || [ -L "$1" ]; then cp -a --parents -- "$1" "$B/home/" && printf 'home\tsaved\t%s\n' "$1" >> "$M"
  else printf 'home\tabsent\t%s\n' "$1" >> "$M"; fi
}
for p in .config/hypr .config/os .config/gtk-3.0 .config/gtk-4.0 .config/qt6ct .config/fontconfig \
         .config/fuzzel .config/fastfetch .config/imv .config/mpv .config/zathura .config/btop .config/nvim \
         .config/bat .config/lazygit .config/starship.toml .config/mimeapps.list .config/obsidian/obsidian.json \
         .local/share/icons/default .local/share/icons/OS-Mono .icons/default .local/share/gtksourceview-4/styles \
         .local/share/applications .claude/skills .agents/skills .gemini/config/skills .bashrc .bash_profile \
         Notes/.obsidian .local/state/os .local/state/os-shell .local/share/os .cache/os attic; do
  save_home "$p"
done
[ -e Notes ] || printf 'home\tabsent\t%s\n' Notes >> "$M"
# Firefox: only the files the theme edits in each profile (profiles themselves are not copied).
for base in .mozilla/firefox .config/mozilla/firefox; do
  [ -e "$base" ] || printf 'home\tabsent\t%s\n' "$base" >> "$M"
  save_home "$base/profiles.ini"
  for prof in "$base"/*/; do
    [ -d "$prof" ] || continue
    for f in chrome/userChrome.css chrome/userContent.css user.js; do save_home "$prof$f"; done
  done
done
command -v gsettings >/dev/null && gsettings list-recursively org.gnome.desktop.interface > "$B/gsettings.txt" 2>/dev/null || true
pacman -Qqe > "$B/packages-explicit.txt"
pacman -Qq  > "$B/packages-all.txt"
systemctl list-unit-files --state=enabled --no-legend > "$B/units-system.txt"
systemctl --user list-unit-files --state=enabled --no-legend > "$B/units-user.txt"
echo "backup: $B"
```

If the user's Obsidian vault is not `~/Notes`, also run `save_home "<vault>/.obsidian"` with the literal
path. Then the system files, as root, keeping owners and modes (ask once; `B` is the literal folder printed above):

```bash
B=/home/USER/os-backup-YYYYMMDD-HHMMSS   # write the literal path
for p in /etc/os /etc/sudoers.d/20-os-passwd /usr/share/wayland-sessions/os-desktop.desktop \
         /etc/xdg/xdg-desktop-portal/hyprland-portals.conf /etc/claude-code/managed-settings.d/50-os-bell.json \
         /etc/modprobe.d/os-nvidia.conf \
         /etc/fonts/local.conf /etc/firefox/policies/policies.json /etc/default/grub.d/os-theme.cfg \
         /boot/grub/grub.cfg /boot/grub/themes/os /usr/share/icons/OS-Mono; do
  if sudo test -e "$p"; then sudo cp -a --parents -- "$p" "$B/system/" && printf 'sys\tsaved\t%s\n' "$p"
  else printf 'sys\tabsent\t%s\n' "$p"; fi
done >> "$B/MANIFEST.tsv"
sudo find "$B/system" -exec stat -c '%a %U:%G %n' {} + > "$B/system-modes.txt"
```

If `/etc/xdg/xdg-desktop-portal/hyprland-portals.conf` was `saved` and `pacman -Qo` says no package owns it,
the package install in step 4(a) stops on a file conflict: ask the user, then move it into the backup
(`sudo mv` to `$B/system/...`, already copied there) before installing. A user's own portal choice belongs in
`~/.config/xdg-desktop-portal/`, which wins over the packaged file.

Check: `column -t -s $'\t' "$B/MANIFEST.tsv"` lists every path; show it to the user. The session also
makes its own copy at its first start (`os-migrate`, `~/.config/os-backup-<date>/`); that is in addition to this one.

## 3. Packages

First bring the system up to date (ask): `sudo pacman -Syu`. Then let the user pick a tier. Each tier
includes the ones above it. Every package below is in the official repositories unless marked AUR.

**Required** (the `depends` of `packaging/arch/PKGBUILD`; route (a) installs them by itself):

```bash
sudo pacman -S --needed hyprland hyprlock hypridle hyprsunset hyprpolkitagent xdg-desktop-portal-hyprland \
  xdg-desktop-portal-gtk wayland libxkbcommon libxkbcommon-x11 vulkan-icd-loader mesa fontconfig freetype2 \
  alsa-lib dbus polkit upower pipewire pipewire-pulse pipewire-alsa wireplumber rtkit gnome-keyring libnotify \
  sudo libxcrypt bash jq grim slurp wf-recorder wl-clipboard wtype playerctl brightnessctl xdg-utils \
  xdg-user-dirs ffmpeg librsvg udisks2 unzip 7zip pacman-contrib fzf zoxide eza fd bat tealdeer starship \
  lazygit neovim git ripgrep hyprpicker tesseract tesseract-data-eng tesseract-data-tur zbar \
  gpu-screen-recorder vdirsyncer khal libsecret opencode pciutils noto-fonts ttf-dejavu ttf-jetbrains-mono \
  ttf-jetbrains-mono-nerd inter-font adw-gtk-theme adwaita-icon-theme adwaita-cursors qt6ct
```

The package requires `hyprland>=0.57` (step 1 checks it). `opencode` is required because the agent's default
harness is `opencode acp`.

**Recommended** (the apps the image preinstalls; `ollama ollama-vulkan` run local models, without them the
agent uses cloud models only):

```bash
sudo pacman -S --needed firefox obsidian ollama ollama-vulkan nodejs npm github-cli imv mpv zathura zathura-pdf-poppler \
  poppler mousepad yt-dlp btop fastfetch fuzzel noto-fonts-cjk noto-fonts-emoji tree-sitter-cli gcc \
  vulkan-swrast mise uv gimp
```

Plus the GPU's packages: Intel `vulkan-intel intel-media-driver` (`libva-intel-driver` for Haswell and
older); AMD `vulkan-radeon`; NVIDIA `nvidia-utils` and the driver from step 1 (`nvidia-prime` on hybrid
laptops, `libva-nvidia-driver` for video decode).

**Optional** (ask per group):

- Coding agents: `openai-codex` (repositories). Claude Code: with an AUR helper, `yay -S claude-code` or
  `paru -S claude-code`; without one, skip the AUR and use npm into the user's prefix (never `/usr`):
  `npm install -g --prefix ~/.npm-global @anthropic-ai/claude-code` (the session puts
  `~/.npm-global/bin` on PATH). The ACP adapters for those harnesses, same way:
  `@zed-industries/claude-code-acp`, `@zed-industries/codex-acp`.
- Local model offload: `ollama-cuda` (NVIDIA) or `ollama-rocm` (AMD).
- Input methods: `fcitx5 fcitx5-gtk fcitx5-qt fcitx5-configtool fcitx5-mozc fcitx5-chinese-addons fcitx5-hangul`.
- Printing: `cups cups-pdf`. Firewall switch: `ufw`. Monitor dimming: `ddcutil`. Fallback compositor: `cage`.
- Hardware services, only if the user does not have them yet: `bluez bluez-utils`, `power-profiles-daemon`.
  Do not install `networkmanager` on a machine that uses another network setup.
- Diagnostics: `vulkan-tools`. Snapshots (btrfs only): `snapper snap-pac`.

No package of the required or recommended tiers comes from the AUR. Never remove a package here; never
swap one the user has for ours (for example `rustup` already provides `rust`, keep it).

## 4. Our programs

Get the source: `git clone https://github.com/executionreverted/llm-first-os.git ~/src/llm-first-os` (or use
the checkout the user gave you). There is no release tag yet, so build from the checkout.

### (a) The package (preferred)

`packaging/arch/PKGBUILD` builds every program and installs it, with the OS files, as the package
`os-desktop`. It prints a warning (`os-desktop.install`), never touches home folders at install time,
and keeps `/etc/os/providers.json` and `/etc/os/opencode.json` as pacman backup files.

```bash
sudo pacman -S --needed base-devel                 # ask
cd ~/src/llm-first-os
git status --short                                 # must be empty: only committed files are built
cd packaging/arch
makepkg -si                                        # builds (long: Rust, whisper.cpp), then asks pacman to install
pacman -Ql os-desktop | head                       # check
git checkout -- PKGBUILD                           # makepkg wrote the built version (0.1.0.rN.gHASH) into it
```

The PKGBUILD builds the commit checked out in this clone (its default source, a `git+file` copy of the
repository; no download, no release tag needed). Afterwards remove what makepkg made in `packaging/arch`:
`src/`, `pkg/`, `llm-first-os/` (a bare copy of the clone) and the `os-desktop-*.pkg.tar.zst` files
(`git -C ~/src/llm-first-os status --ignored packaging/arch` shows them; delete by literal names).

### (b) From source, without pacman

Only if the user refuses a package. Files installed this way are not tracked by pacman, so the steps
below write every installed path to the backup folder for the uninstall.

```bash
sudo pacman -S --needed clang cmake pkgconf vulkan-headers   # ask (makedepends of the PKGBUILD)
if pacman -Q rustup >/dev/null 2>&1; then rustup default stable; else sudo pacman -S --needed rust; fi
cd ~/src/llm-first-os
OS_ROOT="$PWD" OS_TARGET="$PWD/target-linux" bash image/build-shell-linux.sh
```

Then install exactly what `package()` in the PKGBUILD installs (ask; `B` is the literal backup folder):

```bash
set -eu
B=/home/USER/os-backup-YYYYMMDD-HHMMSS
R=target-linux/release; S=image/rootfs; L="$B/installed-files.txt"; : > "$L"
inst() { sudo install -Dm"$1" "$2" "$3" && echo "$3" >> "$L"; }
for f in os-shell os-mcp os-bay os-term os-files os-settings os-agents os-scroll os-note os-ws os-sound \
         os-backdrop os-proof os-update os-stt os-bell os-view os-monitor os-disk os-snap os-models os-cut; do
  inst 755 "$R/$f" "/usr/bin/$f"; done
for f in "$S"/usr/bin/*; do inst 755 "$f" "/usr/bin/${f##*/}"; done
inst 755 packaging/arch/os-migrate /usr/bin/os-migrate
inst 755 packaging/arch/os-desktop-session /usr/bin/os-desktop-session
for f in os-agent-policy os-firewall os-ollama-config os-update-root; do
  inst 755 "$S/usr/lib/os/bin/$f" "/usr/lib/os/bin/$f"; done
inst 755 "$R/os-calendar-sync" /usr/lib/os/bin/os-calendar-sync
inst 755 "$R/os-passwd" /usr/lib/os/bin/os-passwd
inst 440 "$S/etc/sudoers.d/20-os-passwd" /etc/sudoers.d/20-os-passwd
for f in "$S"/usr/lib/systemd/user/os-calendar-sync.*; do inst 644 "$f" "/usr/lib/systemd/user/${f##*/}"; done
for f in "$S"/usr/share/applications/os-*.desktop; do inst 644 "$f" "/usr/share/applications/${f##*/}"; done
inst 644 "$S/usr/share/mime/packages/os-tile.xml" /usr/share/mime/packages/os-tile.xml
inst 644 packaging/arch/os-desktop.desktop /usr/share/wayland-sessions/os-desktop.desktop
inst 644 "$S/etc/pam.d/os-lock" /etc/pam.d/os-lock
for f in "$S"/usr/share/polkit-1/actions/*.policy; do inst 644 "$f" "/usr/share/polkit-1/actions/${f##*/}"; done
(cd "$S" && find etc/os -type f ! -path etc/os/update.pub ! -path etc/os/image && find usr/share/fonts/geist \
  usr/share/icons/OS-Mono usr/share/os -type f) | while read -r f; do inst 644 "$S/$f" "/$f"; done
inst 644 "$S/etc/xdg/xdg-desktop-portal/hyprland-portals.conf" /etc/xdg/xdg-desktop-portal/hyprland-portals.conf
inst 644 "$S/etc/claude-code/managed-settings.d/50-os-bell.json" /etc/claude-code/managed-settings.d/50-os-bell.json
sudo visudo -cq
sudo update-mime-database /usr/share/mime; sudo update-desktop-database -q /usr/share/applications
sudo fc-cache -f; sudo gtk-update-icon-cache -qf /usr/share/icons/OS-Mono
```

Never copy all of `image/rootfs` over `/`: most of it configures the image's own machine (see "What the
image does that this guide does not").

Check either route: `command -v os-shell os-session os-desktop-session os-theme os-ctl`,
`ls /etc/os/hypr/hyprland.lua /usr/share/os/themes /usr/share/os/heartbeat.md /usr/lib/os/bin/os-passwd`,
`sudo visudo -cq`, and `test ! -e /etc/os/image` (the image marker must not be there).

## 5. The look and the session

The look needs no copying into the home folder: at every start `os-desktop-session` runs `os-migrate`
(its own backup), `os-theme auto` (renders GTK, Qt, terminal tools, hyprlock/hypridle, Firefox, Obsidian
and Neovim colours into the user's config; a file without the `os-theme:generated` marker is never
overwritten) and `os-nvim-setup` (copies `/usr/share/os/nvim` only when `~/.config/nvim` has no
config), then `os-session` (Hyprland with `/etc/os/hypr/hyprland.lua`, the shell, the agent skills
linked into `~/.claude/skills` and `~/.agents/skills` where the names are free). The user's own
`~/.config/hypr/hyprland.conf` is not used by this session and not changed.

**Ask which way the session starts:**

- **Display manager** (default when one is present): nothing to do. Its session list now has
  "OS (experimental)" (`/usr/share/wayland-sessions/os-desktop.desktop`). With greetd, the user's
  greeter must list `/usr/share/wayland-sessions` (tuigreet does by default); do not edit their greetd config.
- **Text console** (no display manager): add one marked block to the end of `~/.bash_profile`
  (backed up in step 2). The user logs in on tty1 with their password; no autologin.

```bash
cat >> ~/.bash_profile <<'EOF'
# >>> os-desktop
if [ "$(tty)" = /dev/tty1 ] && [ -z "${WAYLAND_DISPLAY:-}" ]; then /usr/bin/os-desktop-session; fi
# <<< os-desktop
EOF
```

**Optional system tweaks** (ask for each, after step 2 saved them):

- NVIDIA laptops, power saving of an idle GPU:
  `sudo install -Dm644 image/rootfs/etc/modprobe.d/os-nvidia.conf /etc/modprobe.d/os-nvidia.conf`, then a reboot.
- Services, only for packages chosen in step 3 and not enabled yet:
  `sudo systemctl enable --now ollama.service`, `bluetooth.service`, `power-profiles-daemon.service`,
  `cups.socket`. Never disable or replace one the user has.

Installed by step 4 and worth telling the user: the portal choice for Hyprland sessions
(`/etc/xdg/xdg-desktop-portal/hyprland-portals.conf`: GTK file dialogs, gnome-keyring secrets; it applies to
every Hyprland session on the machine, and a user's own `~/.config/xdg-desktop-portal/` file wins over it)
and the Claude Code bell hook (`/etc/claude-code/managed-settings.d/50-os-bell.json`, a Claude Code
managed setting that runs `os-bell`; it does nothing where Claude Code is not installed).

## 6. First run

Log out and pick "OS (experimental)" (or log in on tty1). On a home without
`~/.local/state/os/onboarded` the setup opens by itself: language, keyboard layout, time zone, theme,
performance mode, name, an optional password, the agent's provider and key, workspaces, morning brief.
Every step can be skipped. Tell the user before they start:

- the keyboard and time zone steps change the **system** settings (`localectl`, `timedatectl`; polkit
  asks for the password). Skip them to keep the machine's.
- the AI key is typed into the setup's provider step or later in Settings › Agent. It is saved to
  `~/.config/os/secrets.env` (mode 600). Never ask the user to paste a key into your chat.
- run the setup again: `os-ctl onboarding` inside the session (or Settings › About, "Run setup again").
- Settings › User (password) needs the user in the `wheel` group.

## 7. Verify

Only after the user has started the session (ask them to open a terminal in it, or run these from a
second console as the same user with `HYPRLAND_INSTANCE_SIGNATURE` set):

```bash
hyprctl configerrors                    # must print nothing
pgrep -a -u "$(id -u)" -x os-shell      # running
os-session gpu                          # the GPU decision
tail -n 50 ~/.local/state/os-shell.log  # the session and shell log
tail -n 20 ~/.local/state/os-desktop-session.log ~/.local/state/os/migrate.log
```

| Symptom | Check | Fix |
| --- | --- | --- |
| Black screen or back at login | `~/.local/state/os-shell.log`, `~/.local/state/os-desktop-session.log` | Session does not start when the backup failed (log says so). After two fast crashes it retries in software rendering; `cage` is the last fallback. |
| "Hyprland 0.57 needed" / config errors | `pacman -Q hyprland`, `hyprctl configerrors` | Full `sudo pacman -Syu`; the Lua config cannot run on older Hyprland. |
| NVIDIA: black screen, slow or software rendering | `os-session gpu`, `lsmod \| grep nvidia`, modeset `Y` | Install `nvidia-open`/`nvidia-open-dkms` and `nvidia-utils`, reboot. Pre-Turing cards stay in software rendering. |
| File dialogs, screen sharing or screenshots fail | `systemctl --user status xdg-desktop-portal xdg-desktop-portal-hyprland` | Install `xdg-desktop-portal-hyprland xdg-desktop-portal-gtk`; check `/etc/xdg/xdg-desktop-portal/hyprland-portals.conf` (step 5) and any `~/.config/xdg-desktop-portal/` file; log out and in. |
| Agent does not answer | Settings › Agent; `command -v opencode` | Install the harness (step 3) and set a key or pick a free model. |

## 8. Uninstall and restore

Ask first. `B` is the literal backup folder. Everything the OS made is moved to a new folder, not deleted.

```bash
# 1. Programs
sudo pacman -Rns os-desktop                                  # route (a)
# route (b): review the list, then remove exactly those files (files only, no -r)
#   less "$B/installed-files.txt"; xargs -d '\n' -a "$B/installed-files.txt" sudo rm -f --
# 2. The tty block, if added: delete the lines from "# >>> os-desktop" to "# <<< os-desktop" in ~/.bash_profile
#    (step 3 below restores the saved ~/.bash_profile anyway).
```

```bash
set -eu
B=/home/USER/os-backup-YYYYMMDD-HHMMSS
A="$HOME/os-uninstalled-$(date +%Y%m%d-%H%M%S)"; mkdir -p "$A"
cd "$HOME"
while IFS=$'\t' read -r kind state p; do
  [ "$kind" = home ] || continue
  if [ -e "$p" ] || [ -L "$p" ]; then mkdir -p "$A/$(dirname "$p")"; mv -- "$p" "$A/$p"; fi
  if [ "$state" = saved ]; then mkdir -p "$(dirname "$p")"; cp -a -- "$B/home/$p" "$p"; fi
done < "$B/MANIFEST.tsv"
echo "the OS's files were moved to $A"
```

System files (as root): whatever is there now is moved into the backup folder, then the `saved` ones go
back with their owners and modes:

```bash
B=/home/USER/os-backup-YYYYMMDD-HHMMSS
sudo mkdir -p "$B/removed-system"
while IFS=$'\t' read -r kind state p; do
  [ "$kind" = sys ] || continue
  if sudo test -e "$p"; then sudo mkdir -p "$B/removed-system$(dirname "$p")"; sudo mv -- "$p" "$B/removed-system$p"; fi
  if [ "$state" = saved ]; then sudo cp -a -- "$B/system$p" "$(dirname "$p")/"; fi
done < "$B/MANIFEST.tsv"
sudo visudo -cq
```

If `/etc/default/grub.d/os-theme.cfg` was moved away, run `sudo grub-mkconfig -o /boot/grub/grub.cfg`.
Delete `$B/removed-system` only when the user asks, by its literal path.

Packages and services: show what was added since the backup, and remove only what the user confirms:

```bash
comm -13 <(sort "$B/packages-all.txt") <(pacman -Qq | sort)     # packages installed since the backup
diff <(cut -d' ' -f1 "$B/units-system.txt") <(systemctl list-unit-files --state=enabled --no-legend | cut -d' ' -f1)
diff <(cut -d' ' -f1 "$B/units-user.txt") <(systemctl --user list-unit-files --state=enabled --no-legend | cut -d' ' -f1)
```

Then `sudo pacman -Rns <the confirmed names>` and `sudo systemctl disable --now <unit>` for units the user
wants off. Finally, if a snapper snapshot was taken in step 1, it is still there as a last resort
(`sudo snapper -c root list`).

## What the image does that this guide does not

These are parts of the image's own machine, not of a desktop on someone else's system:

- Disk layout: the OSDROP FAT partition (`/mnt/drop`), btrfs subvolumes, root growing on first boot
  (`os-grow-root`), fstab, GRUB install and its serial console, mkinitcpio hooks, the USB preload
  services (`os-preload`), journald/logind/sysctl/udev/zram tuning, the snapper config.
- Hyper-V guest tools (`hyperv`, `hv_kvp_daemon`).
- The development image's SSH key, `authorized_keys` and sshd. **Never install these.**
- tty1 autologin, `%wheel NOPASSWD: ALL`, the passwordless polkit rules, the firewall setup (`os-firewall
  setup`), user creation, hostname, locale and time zone of the build.
- OS release updates (`os-update` with `/etc/os/update.pub`, `os-update-check.timer`, `os-update-boot`):
  on this install the OS updates with the package (rebuild and reinstall).
- System-wide defaults for other programs: `/etc/xdg/mimeapps.list`, mpv/zathura/fontconfig/Firefox
  policies, `/etc/xdg/nvim`, `/etc/profile.d` login hooks (the session does their work itself), the
  pacman icon hook, entry overrides in `/usr/local/share/applications`, the text editor's GSettings defaults.
- Claude Code installed with npm into `/usr`, and the prefetched Neovim plugins: on this install the
  agents come from step 3 and Neovim downloads its plugins on its first start.

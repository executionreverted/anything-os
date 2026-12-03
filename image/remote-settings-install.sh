# Installs what the settings app's SOUND and BLUETOOTH sections use, and starts the user's PipeWire
# services (user units only; system services and the network are not touched).
sudo -n pacman -S --needed --noconfirm pipewire pipewire-pulse wireplumber bluez bluez-utils 2>&1 | tail -n 6
export XDG_RUNTIME_DIR=/run/user/$(id -u)
systemctl --user start pipewire.socket pipewire-pulse.socket 2>&1
systemctl --user start wireplumber 2>&1
sleep 2
systemctl --user is-active pipewire wireplumber pipewire-pulse 2>&1 | paste -sd' '
timeout 3 wpctl status 2>&1 | head -40

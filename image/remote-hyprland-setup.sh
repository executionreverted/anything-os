# Restarts the session with the Hyprland Lua config and shows configuration errors.
# RESTARTS THE OWNER'S SESSION (getty@tty1). Refuses to run unless called with --restart-session.
[ "${1:-}" = "--restart-session" ] || { echo "refusing: this restarts the session; pass --restart-session"; exit 2; }
sudo rm -f /etc/os/hypr/hyprland.conf
sudo chmod 755 /usr/local/bin/os-ctl /usr/local/bin/os-shell-start /usr/local/bin/os-session
mkdir -p ~/.config/os
rm -f ~/.config/os/display.conf ~/.config/hypr/user.conf
echo 'hl.monitor({ output = "Virtual-1", mode = "1920x1080@60", position = "0x0", scale = 1 })' > ~/.config/os/display.lua
sudo systemctl restart getty@tty1
sleep 15
echo "== processes"; pgrep -a Hyprland; pgrep -a os-shell | head -3
echo "== config errors"
XDG_RUNTIME_DIR=/run/user/1000 HYPRLAND_INSTANCE_SIGNATURE=$(ls -t /run/user/1000/hypr | head -1) hyprctl configerrors 2>&1 | head -20
echo "== monitors"
XDG_RUNTIME_DIR=/run/user/1000 HYPRLAND_INSTANCE_SIGNATURE=$(ls -t /run/user/1000/hypr | head -1) hyprctl monitors 2>&1 | grep -E 'Monitor|@' | head -3

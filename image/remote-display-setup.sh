# For the VM: install wlr-randr, write the display setting, restart the session.
# RESTARTS THE OWNER'S SESSION (getty@tty1). Refuses to run unless called with --restart-session.
[ "${1:-}" = "--restart-session" ] || { echo "refusing: this restarts the session; pass --restart-session"; exit 2; }
sudo pacman -S --noconfirm --needed wlr-randr >/dev/null 2>&1 && echo "wlr-randr installed"
mkdir -p ~/.config/os
echo "Virtual-1 1920x1080" > ~/.config/os/display
sudo systemctl restart getty@tty1
sleep 8
grep -aE 'os-shell-start|Modesetting' ~/.local/state/os-shell.log | tail -n 3

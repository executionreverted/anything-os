# Reloads the Hyprland config (clears a stale config-error banner).
export XDG_RUNTIME_DIR=/run/user/1000
export HYPRLAND_INSTANCE_SIGNATURE=$(ls -t /run/user/1000/hypr | head -1)
ls -la /etc/os/hypr/hyprland.lua && grep -c os-term /etc/os/hypr/hyprland.lua
hyprctl reload && hyprctl configerrors

#!/bin/bash
# Read-only probe: where agent memory lives, Hyprland event socket, free disk, workspace state.
export XDG_RUNTIME_DIR=/run/user/1000
export WAYLAND_DISPLAY=$(cd /run/user/1000 && ls -t | grep -E '^wayland-[0-9]+$' | head -1)
export HYPRLAND_INSTANCE_SIGNATURE=$(ls -t /run/user/1000/hypr | head -1)
echo "== memory candidates"; ls -la ~/.local/share/os ~/.local/share/os/memory ~/.config/os ~/.local/state/os-shell 2>&1 | head -40
find ~ -maxdepth 4 -iname '*memory*' -not -path '*/.cache/*' -not -path '*/node_modules/*' 2>/dev/null | head
echo "== hypr sockets"; ls -la /run/user/1000/hypr/$HYPRLAND_INSTANCE_SIGNATURE/
echo "== workspaces"; hyprctl workspaces -j | head -40; hyprctl activeworkspace -j
echo "== event sample (2s)"; timeout 2 socat -u UNIX-CONNECT:/run/user/1000/hypr/$HYPRLAND_INSTANCE_SIGNATURE/.socket2.sock - 2>&1 | head -5 || echo "socat missing?"; which socat nc python3 jq 2>&1
echo "== disk"; df -h ~ | tail -1
echo "== firefox profiles"; ls ~/.mozilla/firefox 2>&1 | head

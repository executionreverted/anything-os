# Shows the recent shell log (without fps noise) and the agent processes.
grep -avE 'fps:|blade_graphics::hal::resource|naga::' ~/.local/state/os-shell.log | tail -n "${1:-25}" | cut -c1-220
echo "== processes"
pgrep -a os-shell
pgrep -a opencode | cut -c1-120
echo "== layers"
export XDG_RUNTIME_DIR=/run/user/1000
export HYPRLAND_INSTANCE_SIGNATURE=$(ls -t /run/user/1000/hypr 2>/dev/null | head -1)
hyprctl layers 2>/dev/null | head -30

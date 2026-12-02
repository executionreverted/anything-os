# Read-only: lists Hyprland windows (class, workspace, floating, pinned) and the active workspace.
export XDG_RUNTIME_DIR=/run/user/1000
export HYPRLAND_INSTANCE_SIGNATURE=$(ls -t /run/user/1000/hypr | head -1)
hyprctl clients | grep -E "^Window|class:|workspace:|floating:|pinned:|at:|size:"
hyprctl activeworkspace | head -2
hyprctl monitors | grep -E "special|workspace"

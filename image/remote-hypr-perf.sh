# Hyprland render settings and what it renders with.
export XDG_RUNTIME_DIR=/run/user/1000
export HYPRLAND_INSTANCE_SIGNATURE=$(ls -t /run/user/1000/hypr | head -1)
for o in misc:vfr debug:damage_tracking animations:enabled decoration:blur:enabled decoration:shadow:enabled render:direct_scanout misc:render_unfocused_fps; do
  printf '%s = ' "$o"; hyprctl getoption "$o" 2>&1 | head -1
done
hyprctl monitors | grep -E "Monitor|@|refresh|vrr" | head -4
grep -aiE "renderer|EGL|GL_RENDERER|llvmpipe|softpipe|pixman" ~/.local/share/hyprland/hyprland.log 2>/dev/null | head -5
ls -t /run/user/1000/hypr/*/hyprland.log 2>/dev/null | head -1 | xargs -r grep -aiE "GL_RENDERER|EGL_VENDOR|renderer" | head -5

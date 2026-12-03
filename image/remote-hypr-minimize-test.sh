# Tests moving one of OUR OWN test windows to a special "minimized" workspace and back (no other windows touched).
export XDG_RUNTIME_DIR=/run/user/1000
export WAYLAND_DISPLAY=$(cd /run/user/1000 && ls -t | grep -E '^wayland-[0-9]+$' | head -1)
export HYPRLAND_INSTANCE_SIGNATURE=$(ls -t /run/user/1000/hypr | head -1)
hyprctl dispatch 'hl.dsp.exec_cmd("os-term --class os-min-test -e sleep 60")' >/dev/null; sleep 2
addr=$(hyprctl clients -j | jq -r '.[] | select(.class=="os-min-test") | .address' | head -1)
echo "test window: $addr"
for form in \
  "hl.dsp.window.move({ workspace = \"special:minimized\", window = \"address:$addr\", silent = true })" \
  "hl.dsp.window.move({ workspace = \"special:minimized silent\", window = \"address:$addr\" })"; do
  hyprctl dispatch "$form"; sleep 0.5
  echo "after [$form]: $(hyprctl clients -j | jq -r ".[] | select(.address==\"$addr\") | .workspace.name")"
done
hyprctl dispatch "hl.dsp.window.move({ workspace = \"$(hyprctl activeworkspace -j | jq -r .id)\", window = \"address:$addr\" })"; sleep 0.5
echo "restored to: $(hyprctl clients -j | jq -r ".[] | select(.address==\"$addr\") | .workspace.name")"
hyprctl dispatch "hl.dsp.window.close({ window = \"address:$addr\" })" >/dev/null

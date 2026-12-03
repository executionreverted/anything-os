# Installs the four apps + os-ctl from /tmp, opens a test terminal, screenshots its header, then minimizes
# and restores it with os-ctl (only our own test window is touched).
set -u
for b in os-term os-files os-settings os-agents; do
  [ -f /tmp/$b.new ] && sudo install -m 755 /tmp/$b.new /usr/local/bin/$b && rm -f /tmp/$b.new
done
[ -f /tmp/os-ctl.new ] && sudo install -m 755 /tmp/os-ctl.new /usr/local/bin/os-ctl
export XDG_RUNTIME_DIR=/run/user/1000
export WAYLAND_DISPLAY=$(cd /run/user/1000 && ls -t | grep -E '^wayland-[0-9]+$' | head -1)
export HYPRLAND_INSTANCE_SIGNATURE=$(ls -t /run/user/1000/hypr | head -1)
hyprctl dispatch 'hl.dsp.exec_cmd("os-term --class os-wc-test -e sleep 90")' >/dev/null; sleep 2.5
addr=$(hyprctl clients -j | jq -r '.[] | select(.class=="os-wc-test") | .address' | head -1)
hyprctl dispatch "hl.dsp.focus({ window = \"address:$addr\" })" >/dev/null; sleep 0.5
read x y w h < <(hyprctl clients -j | jq -r ".[] | select(.address==\"$addr\") | \"\(.at[0]) \(.at[1]) \(.size[0]) \(.size[1])\"")
grim -g "$((x + w - 360)),$y 360x50" /tmp/shot-wc.png && echo "header screenshot taken"
os-ctl minimize; sleep 0.5
echo "after minimize: $(hyprctl clients -j | jq -r ".[] | select(.address==\"$addr\") | .workspace.name")"
os-ctl restore os-wc-test; echo "restore exit: $?"; sleep 0.5
echo "after restore: $(hyprctl clients -j | jq -r ".[] | select(.address==\"$addr\") | .workspace.name")"
hyprctl dispatch "hl.dsp.window.close({ window = \"address:$addr\" })" >/dev/null

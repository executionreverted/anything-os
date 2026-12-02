# Starts a separate, isolated os-shell test instance (own HOME, no agent, normal window) on an empty
# workspace to screenshot the empty-desktop state, then stops only that instance and switches back.
export XDG_RUNTIME_DIR=/run/user/1000
export WAYLAND_DISPLAY=$(cd /run/user/1000 && ls -t | grep -E '^wayland-[0-9]+$' | head -1)
export HYPRLAND_INSTANCE_SIGNATURE=$(ls -t /run/user/1000/hypr | head -1)
T=/tmp/os-empty-home
rm -rf $T && mkdir -p $T/artifacts
back=$(hyprctl activeworkspace -j | sed -n 's/^ *"id": \(-\?[0-9]*\),.*/\1/p' | head -1)
hyprctl dispatch "hl.dsp.focus({ workspace = 9 })" >/dev/null
HOME=$T OS_AGENT_CMD=false OS_SINGLE_WINDOW=1 OS_FULLSCREEN=1 RUST_LOG=warn /usr/local/bin/os-shell >$T/log 2>&1 &
pid=$!
sleep 4
grim /tmp/shot-empty.png && echo "shot /tmp/shot-empty.png"
kill $pid; sleep 0.5
[ -n "$back" ] && hyprctl dispatch "hl.dsp.focus({ workspace = $back })" >/dev/null
tail -n 5 $T/log
rm -rf $T

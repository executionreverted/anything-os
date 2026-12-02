# Launches the os-term dev build (/tmp/os-term-dev) with a given command, screenshots, then leaves it
# running (remote-term-kill.sh stops only dev instances). Usage: bash remote-term-dev.sh <name> <delay> <os-term args...>
export XDG_RUNTIME_DIR=/run/user/1000
export WAYLAND_DISPLAY=$(cd /run/user/1000 && ls -t | grep -E '^wayland-[0-9]+$' | head -1)
export HYPRLAND_INSTANCE_SIGNATURE=$(ls -t /run/user/1000/hypr | head -1)
name=$1; delay=$2; shift 2
chmod +x /tmp/os-term-dev
hyprctl dispatch "hl.dsp.exec_cmd(\"/tmp/os-term-dev $*\")" >/dev/null 2>&1
sleep 1.5
# Floating windows open at the same spot; bring the newest dev window to the front.
hyprctl dispatch 'hl.dsp.focus({ window = "class:os-term-dev" })' >/dev/null 2>&1; hyprctl dispatch 'hl.dsp.window.alter_zorder({ mode = "top", window = "class:os-term-dev" })' >/dev/null 2>&1
sleep "$delay"
hyprctl clients | awk '/^Window /{blk=""} {blk=blk"\n"$0} /class: os-term-dev/{p=1} p&&/^$/{print blk; p=0}' | head -30
hyprctl activewindow | head -12
grim "/tmp/term-$name.png" && echo "shot /tmp/term-$name.png"
pgrep -af '^/tmp/os-term-dev' | head -4

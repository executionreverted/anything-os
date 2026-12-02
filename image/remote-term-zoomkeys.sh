# Zoom check for the os-term dev build: sends Ctrl+= twice, screenshots, logs received keys, exits it.
export XDG_RUNTIME_DIR=/run/user/1000
export WAYLAND_DISPLAY=$(cd /run/user/1000 && ls -t | grep -E '^wayland-[0-9]+$' | head -1)
export HYPRLAND_INSTANCE_SIGNATURE=$(ls -t /run/user/1000/hypr | head -1)
chmod +x /tmp/os-term-dev
pkill -f '^/tmp/os-term-dev'; sleep 0.5
hyprctl dispatch 'hl.dsp.exec_cmd("env RUST_LOG=os_term=debug /tmp/os-term-dev --class os-term-dev -e bash /tmp/remote-term-demo.sh beam 60 > /tmp/os-term-dev.log 2>&1")' >/dev/null 2>&1
sleep 2
k() { hyprctl dispatch "hl.dsp.send_shortcut({mods=\"$1\", key=\"$2\", window=\"class:os-term-dev\"})" >/dev/null; sleep 0.2; }
raise() { hyprctl dispatch 'hl.dsp.focus({ window = "class:os-term-dev" })' >/dev/null 2>&1; hyprctl dispatch 'hl.dsp.window.alter_zorder({ mode = "top", window = "class:os-term-dev" })' >/dev/null 2>&1; }
raise; sleep 0.5; grim /tmp/term-z-0.png
k CTRL equal; k CTRL equal; k CTRL KP_Add; sleep 0.5; raise; sleep 0.3; grim /tmp/term-z-1.png
grep -a 'key ' /tmp/os-term-dev.log
pkill -f '^/tmp/os-term-dev'

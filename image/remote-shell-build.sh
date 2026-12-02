# Sends a tile-building prompt to os-shell, waits for the render_ui tool call, then briefly shows an
# empty workspace and takes shots of the ghost module / print-in, and switches back. Closes nothing.
export XDG_RUNTIME_DIR=/run/user/1000
export WAYLAND_DISPLAY=$(cd /run/user/1000 && ls -t | grep -E '^wayland-[0-9]+$' | head -1)
export HYPRLAND_INSTANCE_SIGNATURE=$(ls -t /run/user/1000/hypr | head -1)
LOG=~/.local/state/os-shell.log
start=$(wc -l < $LOG)
echo "Put a new 1x1 tile on the desktop with render_ui: id probe-agent2, title Probe two, tone inverse, spec a single Metric with label Test and value 7. Then reply with one short sentence." >> ~/.local/state/os-shell/inbox
for i in $(seq 1 240); do
  sleep 0.25
  if tail -n +$start $LOG | grep -aq '⚙ os_render_ui'; then echo "tool call after ${i}x250ms"; break; fi
done
grim /tmp/shot-build0.png
back=$(hyprctl activeworkspace -j | sed -n 's/^ *"id": \(-\?[0-9]*\),.*/\1/p' | head -1)
hyprctl dispatch "hl.dsp.focus({ workspace = 9 })" >/dev/null
sleep 0.5; grim /tmp/shot-build1.png
sleep 0.6; grim /tmp/shot-build2.png
sleep 1.5; grim /tmp/shot-build3.png
[ -n "$back" ] && hyprctl dispatch "hl.dsp.focus({ workspace = $back })" >/dev/null
tail -n +$start $LOG | grep -aE '\[canvas\]|\[system\]|\[agent\]' | tail -n 8

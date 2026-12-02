# Runs a second os-shell instance briefly (normal window, then layer-shell) and checks what Hyprland sees.
export XDG_RUNTIME_DIR=/run/user/1000
export HYPRLAND_INSTANCE_SIGNATURE=$(ls -t /run/user/1000/hypr | head -1)
export WAYLAND_DISPLAY=$(cd /run/user/1000 && ls -t | grep -E '^wayland-[0-9]+$' | head -1)
export OS_AGENT_CMD="true"   # no real agent for the probe
for mode in single layer; do
  echo "===== $mode"
  if [ "$mode" = single ]; then export OS_SINGLE_WINDOW=1; else unset OS_SINGLE_WINDOW; fi
  WAYLAND_DEBUG=1 RUST_LOG=info /usr/local/bin/os-shell > /tmp/probe-$mode.log 2>&1 &
  pid=$!
  sleep 4
  echo "-- hyprland clients:"; hyprctl clients 2>/dev/null | grep -E 'class:|title:|mapped|size:' | head -8
  echo "-- hyprland layers:"; hyprctl layers 2>/dev/null | grep -E 'namespace|xywh' | head -6
  kill $pid 2>/dev/null; wait $pid 2>/dev/null
  echo "-- wayland requests (counts):"
  grep -aoE '-> (xdg_wm_base|xdg_surface|xdg_toplevel|zwlr_layer_shell_v1|zwlr_layer_surface_v1|wl_surface)@[0-9]+\.[a-z_]+' /tmp/probe-$mode.log | sed 's/@[0-9]*//' | sort | uniq -c | head -20
  echo "-- configure events:"; grep -acE 'configure\(' /tmp/probe-$mode.log
  grep -aiE 'error|panic|protocol' /tmp/probe-$mode.log | grep -v 'WAYLAND_DEBUG' | head -5 | cut -c1-200
done

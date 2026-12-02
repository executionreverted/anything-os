# Shows what the probe log contains: the first lines and Wayland object creations.
f=/tmp/probe-${1:-single}.log
echo "lines: $(wc -l < "$f")"
echo "-- first lines"; head -n 12 "$f" | cut -c1-200
echo "-- interfaces bound/created"
grep -aoE '(wl_registry|wl_compositor|xdg_wm_base|zwlr_layer_shell_v1|wl_surface|xdg_toplevel|zwlr_layer_surface_v1)@[0-9]+' "$f" | sed 's/@.*//' | sort | uniq -c
echo "-- x11 / connection mentions"; grep -aiE 'x11|xcb|display|connect' "$f" | grep -v WAYLAND | head -5 | cut -c1-200

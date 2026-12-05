sudo install -m 755 /tmp/os-shell.new /usr/local/bin/os-shell
[ -f /tmp/os-mcp.new ] && sudo install -m 755 /tmp/os-mcp.new /usr/local/bin/os-mcp
backdrop=
ws=
stt=
for b in os-term os-files os-settings os-agents os-scroll os-ws os-backdrop os-proof os-update os-stt os-bell os-bay os-view os-monitor; do
  if [ -f /tmp/$b.new ]; then
    [ "$b" = os-backdrop ] && ! cmp -s /tmp/$b.new /usr/local/bin/$b && backdrop=1
    [ "$b" = os-ws ] && ! cmp -s /tmp/$b.new /usr/local/bin/$b && ws=1
    [ "$b" = os-stt ] && ! cmp -s /tmp/$b.new /usr/local/bin/$b && stt=1
    sudo install -m 755 /tmp/$b.new /usr/local/bin/$b && rm -f /tmp/$b.new
  fi
done
# A new light field: its supervisor (os-backdrop-start) starts the new binary a second later.
[ -n "$backdrop" ] && pkill -x os-backdrop && echo "os-backdrop restarted"
# A new workspace daemon: its supervisor (os-ws daemon --supervise) starts the new binary again.
[ -n "$ws" ] && pkill -f '^/usr/local/bin/os-ws daemon$' && echo "os-ws daemon restarted"
# A new dictation engine: stop the old server; the next dictation starts the new one.
[ -n "$stt" ] && pkill -x os-stt && echo "os-stt server stopped"
# Hyprland reloads its config by itself when the file changes.
# Copy next to it, then rename (atomic), so Hyprland's file watcher never sees a missing config; then reload.
# binds.lua (the shortcut table hyprland.lua loads) goes in first.
changed=
for f in binds hyprland; do
  if [ -f /tmp/$f.lua.new ] && ! cmp -s /tmp/$f.lua.new /etc/os/hypr/$f.lua; then
    sudo install -m 644 /tmp/$f.lua.new /etc/os/hypr/.$f.lua.tmp && sudo mv -f /etc/os/hypr/.$f.lua.tmp /etc/os/hypr/$f.lua && changed=1
  fi
done
if [ -n "$changed" ]; then
  XDG_RUNTIME_DIR=/run/user/1000 HYPRLAND_INSTANCE_SIGNATURE=$(ls -t /run/user/1000/hypr | head -1) hyprctl reload >/dev/null && echo "hyprland config reloaded"
fi
pkill -x os-shell
sleep 4
if pgrep -x os-shell >/dev/null; then echo "os-shell restarted"; else echo "WARNING: os-shell is not running"; fi
grep -aE 'os-session|\[system\]|\[agent\]' ~/.local/state/os-shell.log | tail -n 4

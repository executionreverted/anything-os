# Restarts the session (for os-session changes), opens the settings panel and takes a screenshot.
sudo systemctl restart getty@tty1
sleep 12
echo "/settings" >> ~/.local/state/os-shell/inbox
sleep 3
grep -aE '\[system\]|\[inbox\]' ~/.local/state/os-shell.log | sed 's/^\[[^]]*\] *//' | tail -n 4
echo "key present in agent environment: $(tr '\0' '\n' < /proc/$(pgrep -f 'opencode acp' | head -1)/environ 2>/dev/null | grep -c '^OPENCODE_API_KEY=')"
XDG_RUNTIME_DIR=/run/user/1000 WAYLAND_DISPLAY=wayland-0 grim /tmp/screen.png && echo "screenshot taken"

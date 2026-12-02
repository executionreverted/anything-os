# Tests the shell's agent connection: first boot (new session) and restart (resume).
LOG=~/.local/state/os-shell.log
show() { grep -aE '\[system\]|\[agent\]|\[prompt done\]|panic' "$LOG" | sed 's/^\[[^]]*\] *//' | tail -n "$1"; }

echo "== 1) first boot (waiting 25 s)"
sleep 25
show 8
echo "session file: $(cat ~/.local/state/os-shell/session 2>/dev/null)"

echo "== 2) restarting shell -> should resume the same session (30 s)"
pkill -x os-shell
sleep 30
show 6
echo "session file: $(cat ~/.local/state/os-shell/session 2>/dev/null)"

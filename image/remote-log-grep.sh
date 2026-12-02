# Shows log lines from the latest os-shell start that match a pattern. Usage: bash remote-log-grep.sh <regex>
LOG=~/.local/state/os-shell.log
start=$(grep -an 'connecting to agent' "$LOG" | tail -1 | cut -d: -f1)
tail -n +"$((start - 40))" "$LOG" | grep -aiE "${1:-wayland|x11|layer|error|warn|panic}" | grep -vE 'fps:' | head -40 | cut -c1-240
echo "== env of os-shell"
tr '\0' '\n' < /proc/$(pgrep -x os-shell | head -1)/environ | grep -E '^(WAYLAND_DISPLAY|DISPLAY|XDG_SESSION_TYPE|HYPRLAND_INSTANCE_SIGNATURE|XDG_RUNTIME_DIR)=' | cut -c1-80

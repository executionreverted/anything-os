# Shows the raw log since the latest os-shell start (fps lines removed). Usage: bash remote-log-raw.sh [lines]
LOG=~/.local/state/os-shell.log
start=$(grep -an 'connecting to agent' "$LOG" | tail -1 | cut -d: -f1)
tail -n +"$((start - 25))" "$LOG" | grep -avE 'fps:' | head -n "${1:-60}" | cut -c1-240

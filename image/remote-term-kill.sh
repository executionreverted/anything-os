# Stops only the os-term dev instances started from /tmp (never the installed os-term) and checks for zombies.
pkill -f '^/tmp/os-term-dev' && echo "stopped dev instances" || echo "no dev instances"
sleep 1
pgrep -af '^/tmp/os-term-dev' || echo "none left"
ps -eo pid,ppid,stat,comm | awk '$3 ~ /Z/' | head

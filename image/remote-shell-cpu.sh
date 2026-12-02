# Read-only: CPU used by os-shell over 10 s (percent of one core), from /proc.
pid=$(pgrep -xo os-shell)
hz=$(getconf CLK_TCK)
a=$(awk '{print $14+$15}' /proc/$pid/stat); sleep 10; b=$(awk '{print $14+$15}' /proc/$pid/stat)
echo "os-shell pid $pid: $(( (b - a) * 100 / hz / 10 ))% of one core over 10 s"

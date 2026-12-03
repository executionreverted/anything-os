#!/bin/bash
# Measures os-backdrop against its budget (idle 0 fps, Lean thinking <= 3% CPU, covered 0 fps): CPU time
# from /proc/<pid>/stat (utime+stime, all threads) over fixed windows, for the backdrop and for Hyprland
# (which recomposites every backdrop frame). Steers the field only through `os-backdrop ctl`: no input,
# no restarts. Leaves the field idle with no focus.
# Usage: remote-backdrop-perf.sh [secs] [cover]
#   secs   window length (default 60)
#   cover  also opens one os-term on the current workspace (visible on screen) to check that a covered
#          backdrop draws nothing while thinking, then closes it.
set -u
SECS=${1:-60}
COVER=${2:-}
export XDG_RUNTIME_DIR=/run/user/$(id -u)
export HYPRLAND_INSTANCE_SIGNATURE=$(ls -t "$XDG_RUNTIME_DIR/hypr" | head -1)
CTL="/usr/local/bin/os-backdrop ctl"
HZ=$(getconf CLK_TCK)
BD=$(pgrep -xo os-backdrop) || { echo "os-backdrop is not running"; exit 1; }
HY=$(pgrep -xo Hyprland)
echo "os-backdrop pid $BD, tier $(cat "$XDG_RUNTIME_DIR/os/gfx-tier" 2>/dev/null), Hyprland pid $HY, $(nproc) cpus, LP_NUM_THREADS=$(tr '\0' '\n' < /proc/$BD/environ | sed -n 's/^LP_NUM_THREADS=//p')"

ticks() { awk '{print $14 + $15}' "/proc/$1/stat"; }
# window <label> <secs>: CPU of both processes over the window, % of one core and ms in total.
window() {
  local b0 h0 b1 h1
  b0=$(ticks "$BD"); h0=$(ticks "$HY")
  sleep "$2"
  b1=$(ticks "$BD"); h1=$(ticks "$HY")
  awk -v l="$1" -v s="$2" -v hz="$HZ" -v b=$((b1 - b0)) -v h=$((h1 - h0)) 'BEGIN {
    printf "%-34s backdrop %5.2f%% (%6.0f ms)   hyprland %5.2f%% (%6.0f ms)\n", l, 100*b/hz/s, 1000*b/hz, 100*h/hz/s, 1000*h/hz }'
}

$CTL ping
$CTL focus null >/dev/null
$CTL state idle >/dev/null
sleep 5
window "idle (settled)" "$SECS"

# One state change = one re-render on Lean: the light preset on for 2 s, then back (2 frames).
b0=$(ticks "$BD")
$CTL light center intensity 1.0 ttl_s 2 >/dev/null
sleep 5
b1=$(ticks "$BD")
awk -v hz="$HZ" -v d=$((b1 - b0)) 'BEGIN { printf "%-34s %.0f ms CPU per frame (2 frames, clock tick %d ms)\n", "one Lean frame", 1000*d/hz/2, 1000/hz }'

$CTL state thinking >/dev/null
window "thinking (3 rings, then steady)" "$SECS"
$CTL state idle >/dev/null
sleep 3

# A busy turn: a tool call every 2 s, the agent's lamp on a tile left of centre.
$CTL focus 0.3 0.4 0.24 0.2 >/dev/null
$CTL state thinking >/dev/null
( end=$((SECONDS + SECS)); while [ $SECONDS -lt $end ]; do $CTL state tool >/dev/null; sleep 2; done ) &
window "tool call every 2 s" "$SECS"
wait
$CTL focus null >/dev/null
$CTL state idle >/dev/null
sleep 3

if [ "$COVER" = cover ]; then
  before=$(hyprctl clients -j | jq -r '.[] | select(.class == "os-term") | .address' | sort)
  hyprctl dispatch 'hl.dsp.exec_cmd("os-term")' >/dev/null
  sleep 3
  after=$(hyprctl clients -j | jq -r '.[] | select(.class == "os-term") | .address' | sort)
  addr=$(comm -13 <(echo "$before") <(echo "$after") | head -1)
  $CTL state thinking >/dev/null
  window "thinking, workspace covered" "$SECS"
  $CTL state idle >/dev/null
  [ -n "$addr" ] && hyprctl dispatch "hl.dsp.window.close({ window = \"address:$addr\" })" >/dev/null
  sleep 2
fi

$CTL ping
echo "budget: idle ~0%; thinking <= 3% on Lean; covered ~0%"

# Detail-panel slide check for os-files: the panel must enter from the window's right edge while the
# list narrows (open), leave to the right while the list widens (close), and crossfade on reselection.
# Captures bursts of frames during the open and the close plus the settled states, and idle CPU at rest.
# Uses a fake HOME, its own test folder and its own binary copy; raises and kills only its own window.
export XDG_RUNTIME_DIR=/run/user/1000
export WAYLAND_DISPLAY=$(cd /run/user/1000 && ls -t | grep -E '^wayland-[0-9]+$' | head -1)
export HYPRLAND_INSTANCE_SIGNATURE=$(ls -t /run/user/1000/hypr | head -1)
if hyprctl clients | grep -qE "class: os-files$"; then echo "another os-files window is open; not touching it, aborting"; exit 1; fi
chmod +x /tmp/os-files-slide
T=/home/cnr/osf-slide; FH=/tmp/osf-slide-home
rm -rf "$T" "$FH"; mkdir -p "$T/projects/demo" "$T/photos" "$FH/Documents" "$FH/attic"
for i in 1 2 3; do echo x > "$T/projects/f$i.txt"; done
printf '# Notes\n\nThe detail panel slides in from the right edge.\n- one spring\n- no idle frames\n' > "$T/notes.md"
printf 'fn main() {\n    println!("hello");\n}\n' > "$T/main.rs"
rm -f /tmp/osfs-*.png
hyprctl dispatch "hl.dsp.exec_cmd(\"env HOME=$FH /tmp/os-files-slide $T > /tmp/os-files-slide.log 2>&1\")" >/dev/null 2>&1
sleep 3
PID=$(pgrep -f "^/tmp/os-files-slide" | head -1); echo "pid $PID"
raise() { hyprctl dispatch 'hl.dsp.window.alter_zorder({mode="top", window="class:os-files"})' >/dev/null; }
k() { hyprctl dispatch "hl.dsp.send_shortcut({mods=\"$1\", key=\"$2\", window=\"class:os-files\"})" >/dev/null; sleep ${3:-0.35}; }
geo() { hyprctl clients | awk 'BEGIN{RS=""} /class: os-files($|[^-])/{match($0,/at: [0-9-]+,[0-9-]+/); a=substr($0,RSTART+4,RLENGTH-4); match($0,/size: [0-9]+,[0-9]+/); b=substr($0,RSTART+6,RLENGTH-6); sub(",","x",b); print a" "b; exit}'; }
G=""; shot() { grim -g "$G" "/tmp/osfs-$1.png"; }
burst() { local t0=$(date +%s%N); for i in 1 2 3 4 5 6; do shot "$1-$i"; echo "$1-$i at $(( ($(date +%s%N)-t0)/1000000 )) ms"; done; }
raise; sleep 0.3; G=$(geo); echo "geo $G"
shot 0-closed
k "" Down 0.2; k "" Down 0.2
k "" space 0; burst 1-open; sleep 0.5; shot 2-settled
k "" Down 0; burst 3-reselect; sleep 0.4; shot 4-reselected
a=$(awk '{print $14+$15}' /proc/$PID/stat); sleep 3; b=$(awk '{print $14+$15}' /proc/$PID/stat)
echo "idle CPU ticks over 3 s with the panel open: $((b-a))"
k "" Escape 0; burst 5-close; sleep 0.5; shot 6-closed
a=$(awk '{print $14+$15}' /proc/$PID/stat); sleep 3; b=$(awk '{print $14+$15}' /proc/$PID/stat)
echo "idle CPU ticks over 3 s with the panel closed: $((b-a))"
k "" space 0.6; shot 7-space-open; k "" space 0.6; shot 8-space-closed
kill "$PID"
grep -iE "error|panic" /tmp/os-files-slide.log | grep -v zbus | head -5
ls /tmp/osfs-*.png

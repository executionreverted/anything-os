# Detail-panel check for os-files: opens the panel with Space (same path as a single click), morphs it
# across items, previews an image and text, retracts it, and measures idle CPU (should be ~0 at rest).
# Uses a fake HOME and its own test folder; raises and kills only its own window.
export XDG_RUNTIME_DIR=/run/user/1000
export WAYLAND_DISPLAY=$(cd /run/user/1000 && ls -t | grep -E '^wayland-[0-9]+$' | head -1)
export HYPRLAND_INSTANCE_SIGNATURE=$(ls -t /run/user/1000/hypr | head -1)
pgrep -f "^/tmp/os-files" >/dev/null && pkill -f "^/tmp/os-files"; sleep 0.5
chmod +x /tmp/os-files
T=/home/cnr/osf-test; FH=/tmp/osf-home
rm -rf "$T" "$FH"; mkdir -p "$T/projects/demo" "$T/photos" "$FH/Documents" "$FH/attic"
for i in 1 2 3; do echo x > "$T/projects/f$i.txt"; done
printf '# Notes\n\nThe detail panel should morph in from the right.\n- spring motion\n- no idle frames\n' > "$T/notes.md"
printf 'fn main() {\n    println!("hello");\n}\n' > "$T/main.rs"
head -c 300000 /dev/urandom > "$T/backup.tar.gz"
IMG=$(find /usr/share -name '*.png' -size +20k 2>/dev/null | head -1); cp "$IMG" "$T/photo.png"; echo "image: $IMG"
rm -f /tmp/osfp-*.png
hyprctl dispatch "hl.dsp.exec_cmd(\"env HOME=$FH /tmp/os-files $T > /tmp/os-files.log 2>&1\")" >/dev/null 2>&1
sleep 3
raise() { hyprctl dispatch 'hl.dsp.window.alter_zorder({mode="top", window="class:os-files"})' >/dev/null; }
k() { hyprctl dispatch "hl.dsp.send_shortcut({mods=\"$1\", key=\"$2\", window=\"class:os-files\"})" >/dev/null; sleep ${3:-0.35}; }
geo() { hyprctl clients | awk 'BEGIN{RS=""} /class: os-files($|[^-])/{match($0,/at: [0-9-]+,[0-9-]+/); a=substr($0,RSTART+4,RLENGTH-4); match($0,/size: [0-9]+,[0-9]+/); b=substr($0,RSTART+6,RLENGTH-6); sub(",","x",b); print a" "b; exit}'; }
G=""; shot() { grim -g "$G" "/tmp/osfp-$1.png"; }
raise; sleep 0.3; G=$(geo); echo "geo $G"
k "" Down 0.2; k "" Down 0.2
k "" space 0.06; shot 1-opening; sleep 0.6; shot 2-open-folder
k "" Down 0.5; shot 3-morph-next
k "" n; k "" o; k "" t; sleep 0.4; shot 4-text
k "" Escape; k "" p; k "" h; k "" o; k "" t; k "" o; k "" "period"; sleep 0.6; shot 5-image
PID=$(pgrep -f "^/tmp/os-files" | head -1)
a=$(awk '{print $14+$15}' /proc/$PID/stat); sleep 3; b=$(awk '{print $14+$15}' /proc/$PID/stat)
echo "idle CPU ticks over 3 s with the panel open: $((b-a))"
k "" Escape 0.2; k "" Escape 0.08; shot 6-retracting; sleep 0.6; shot 7-closed
pkill -f "^/tmp/os-files"
grep -iE "error|panic" /tmp/os-files.log | grep -v zbus | head -5
ls /tmp/osfp-*.png

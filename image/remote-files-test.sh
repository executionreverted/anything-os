# Launches os-files (/tmp/os-files) on a test folder as a Hyprland window and takes a screenshot.
# Only touches its own instance (pkill -f /tmp/os-files) and its own test folder ~/osf-test.
export XDG_RUNTIME_DIR=/run/user/1000
export WAYLAND_DISPLAY=$(cd /run/user/1000 && ls -t | grep -E '^wayland-[0-9]+$' | head -1)
export HYPRLAND_INSTANCE_SIGNATURE=$(ls -t /run/user/1000/hypr | head -1)
chmod +x /tmp/os-files
pkill -f /tmp/os-files; sleep 0.5
T=$HOME/osf-test
mkdir -p "$T/projects/demo" "$T/photos"
[ -f "$T/notes.md" ] || printf '# notes\n' > "$T/notes.md"
[ -f "$T/main.rs" ] || printf 'fn main() {}\n' > "$T/main.rs"
[ -f "$T/backup.tar.gz" ] || head -c 300000 /dev/urandom > "$T/backup.tar.gz"
[ -f "$T/photo.png" ] || cp /tmp/x.png "$T/photo.png" 2>/dev/null || printf 'x' > "$T/photo.png"
[ -f "$T/run.sh" ] || { printf '#!/bin/sh\necho hi\n' > "$T/run.sh"; chmod +x "$T/run.sh"; }
[ -f "$T/tool" ] || { printf 'x' > "$T/tool"; chmod +x "$T/tool"; }
[ -f "$T/data.bin" ] || head -c 5000000 /dev/zero > "$T/data.bin"
[ -f "$T/.hidden" ] || printf 'x' > "$T/.hidden"
hyprctl dispatch "hl.dsp.exec_cmd(\"env RUST_LOG=info /tmp/os-files $T > /tmp/os-files.log 2>&1\")" >/dev/null 2>&1
sleep 3
hyprctl clients | grep -E "class: os-files" && echo "os-files window is up"
grim /tmp/osf-shot.png && echo "screenshot taken"
which wtype ydotool 2>/dev/null
tail -5 /tmp/os-files.log

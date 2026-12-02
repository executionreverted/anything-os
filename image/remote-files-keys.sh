# Drives /tmp/os-files with keyboard shortcuts (hl.dsp.send_shortcut to class os-files only) and
# takes screenshots. Uses a fake HOME (/tmp/osf-home) so the attic and the agent inbox writes stay
# out of the real ~/attic and the shell's real inbox. Only kills its own instance.
export XDG_RUNTIME_DIR=/run/user/1000
export WAYLAND_DISPLAY=$(cd /run/user/1000 && ls -t | grep -E '^wayland-[0-9]+$' | head -1)
export HYPRLAND_INSTANCE_SIGNATURE=$(ls -t /run/user/1000/hypr | head -1)
chmod +x /tmp/os-files
pkill -f /tmp/os-files; sleep 0.5
T=/home/cnr/osf-test
FH=/tmp/osf-home
rm -rf "$FH"; mkdir -p "$FH/Documents" "$FH/Downloads"
rm -rf "$T"; mkdir -p "$T/projects/demo" "$T/photos"
printf '# notes\n' > "$T/notes.md"; printf 'fn main() {}\n' > "$T/main.rs"
head -c 300000 /dev/urandom > "$T/backup.tar.gz"; printf 'x' > "$T/photo.png"
printf '#!/bin/sh\necho hi\n' > "$T/run.sh"; chmod +x "$T/run.sh"
printf 'x' > "$T/tool"; chmod +x "$T/tool"
head -c 5000000 /dev/zero > "$T/data.bin"; printf 'x' > "$T/.hidden"
rm -f /tmp/osf-*.png
hyprctl dispatch "hl.dsp.exec_cmd(\"env HOME=$FH OS_LANG=${OSF_LANG:-en} RUST_LOG=os_files=info /tmp/os-files $T > /tmp/os-files.log 2>&1\")" >/dev/null 2>&1
sleep 3
k() { hyprctl dispatch "hl.dsp.send_shortcut({mods=\"$1\", key=\"$2\", window=\"class:os-files\"})" >/dev/null; sleep 0.35; }
shot() { sleep 0.4; grim "/tmp/osf-$1.png"; }
shot 1-start
k "" Down; k "" Down; k "" Down; shot 2-select
k "" n; k "" o; shot 3-filter
k "" Escape; k CTRL h; k CTRL l; shot 4-grid-hidden
# data.bin is the 4th visible item with hidden on? select by filter instead
k CTRL l; k "" d; k "" a; k "" t; k SHIFT F10; shot 5-menu
k "" 7; sleep 0.5; shot 6-after-attic
echo "--- attic:"; find "$FH/attic" -maxdepth 2; cat "$FH"/attic/*/.attic.json; echo
ls "$T"/data.bin 2>&1
k "" Escape; k "" m; k "" a; k "" i; k SHIFT F10; k "" 6
echo "--- inbox:"; cat "$FH/.local/state/os-shell/inbox"
k "" Escape; k SHIFT F10; k "" 5; shot 7-newfolder
k "" a; k "" b; k "" c; k "" Return; sleep 0.3
echo "--- after new folder + rename:"; ls "$T"
k "" Return; shot 8-in-abc
k "" BackSpace; shot 9-back-up
hyprctl clients | grep -c "class: os-files"
echo "--- log:"; grep -v zbus /tmp/os-files.log | grep -v tracing | tail -8

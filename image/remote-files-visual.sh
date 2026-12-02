# Visual check of os-files: raises only its own window, opens the context menu and inline rename,
# and screenshots just the window region. Uses fake HOME /tmp/osf-home (no real attic/inbox writes).
export XDG_RUNTIME_DIR=/run/user/1000
export WAYLAND_DISPLAY=$(cd /run/user/1000 && ls -t | grep -E '^wayland-[0-9]+$' | head -1)
export HYPRLAND_INSTANCE_SIGNATURE=$(ls -t /run/user/1000/hypr | head -1)
pkill -f /tmp/os-files; sleep 0.5
T=/home/cnr/osf-test; FH=/tmp/osf-home; mkdir -p "$FH/Documents" "$FH/artifacts" "$FH/attic"
rm -f /tmp/osfv-*.png
hyprctl dispatch "hl.dsp.exec_cmd(\"env HOME=$FH OS_LANG=${OSF_LANG:-en} /tmp/os-files $T > /tmp/os-files.log 2>&1\")" >/dev/null 2>&1
sleep 3
raise() { hyprctl dispatch 'hl.dsp.window.alter_zorder({mode="top", window="class:os-files"})'; }
k() { hyprctl dispatch "hl.dsp.send_shortcut({mods=\"$1\", key=\"$2\", window=\"class:os-files\"})" >/dev/null; sleep 0.35; }
geo() { hyprctl clients | awk 'BEGIN{RS=""} /class: os-files($|[^-])/{match($0,/at: [0-9-]+,[0-9-]+/); a=substr($0,RSTART+4,RLENGTH-4); match($0,/size: [0-9]+,[0-9]+/); b=substr($0,RSTART+6,RLENGTH-6); sub(",","x",b); print a" "b; exit}'; }
shot() { raise >/dev/null; sleep 0.5; grim -g "$(geo)" "/tmp/osfv-$1.png"; }
k "" Down; k "" Down; k "" Down; k "" Down
k SHIFT F10; shot 1-menu
k "" Escape; k "" F2; k "" x; shot 2-rename
k "" Escape; k CTRL l; k "" Right; shot 3-grid
k CTRL l; k "" z; k "" z; shot 4-nomatch
k "" Escape
touch "$T/zz-watch-test.txt"; sleep 1.6; shot 5-watch; rm -f "$T/zz-watch-test.txt"
pkill -f /tmp/os-files
echo "geo: $(geo)"; ls /tmp/osfv-*.png

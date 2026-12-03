# Live-update check for the SOUND section: creates the audio fixture, opens /tmp/os-settings on SOUND,
# removes the fixture while it is visible and screenshots this window before/after (the section
# re-reads PipeWire every 2 s). Closes only the window it opened; other os-settings windows stay.
export XDG_RUNTIME_DIR=/run/user/1000
export WAYLAND_DISPLAY=$(cd /run/user/1000 && ls -t | grep -E '^wayland-[0-9]+$' | head -1)
export HYPRLAND_INSTANCE_SIGNATURE=$(ls -t /run/user/1000/hypr | head -1)
bash /tmp/remote-settings-audio-fixture.sh up 2>/dev/null | grep -E '^pid|Test'
hyprctl dispatch "hl.dsp.exec_cmd(\"env OS_SETTINGS_SECTION=sound /tmp/os-settings >/tmp/os-settings-live.log 2>&1\")" >/dev/null 2>&1
sleep 4
PID=$(pgrep -f '^/tmp/os-settings' | head -1)
# Geometry of this window: "at: x,y" and "size: w,h" of the client with our pid.
GEO=$(hyprctl clients | awk -v pid="$PID" '/^Window/{at="";sz=""} /at:/{at=$2} /size:/{sz=$2} /pid:/{if($2==pid){split(sz,s,",");print at" "s[1]"x"s[2]}}')
echo "window pid $PID geometry $GEO"
shot() { if [ -n "$GEO" ]; then grim -g "$GEO" "$1"; else grim "$1"; fi; }
shot /tmp/shot-settings-live-before.png
bash /tmp/remote-settings-audio-fixture.sh down 2>/dev/null | grep -E 'removed|stopped'
sleep 4
shot /tmp/shot-settings-live-after.png
ps -o pid,pcpu,rss,etime -p "$PID"
kill "$PID"

# Test fixture for the settings app's SOUND section (the dev VM has no sound card).
#   up   : creates two virtual outputs, one virtual microphone and a silent playback stream
#   down : removes exactly what "up" created (the osset_* nodes and the stream started here)
# Only the virtual nodes' volumes are touched; nothing of the user's audio setup changes.
export XDG_RUNTIME_DIR=/run/user/$(id -u)
IDS=/tmp/os-settings-audio.ids
node() { # name description class channels
  pw-cli create-node adapter "{ factory.name=support.null-audio-sink node.name=$1 node.description=\"$2\" media.class=$3 audio.position=[$4] object.linger=true monitor.channel-volumes=true }" >/dev/null
}
# wpctl id of a node by its description
wid() { wpctl status | grep -m1 "$1" | grep -oE '[0-9]+\.' | head -1 | tr -d .; }
case "${1:-up}" in
  up)
    : > $IDS
    for spec in "osset_speakers|Test Speakers|Audio/Sink|FL,FR" "osset_hdmi|Test HDMI|Audio/Sink|FL,FR" "osset_mic|Test Microphone|Audio/Source/Virtual|MONO"; do
      IFS='|' read -r n d c ch <<< "$spec"
      [ -n "$(wid "$d")" ] || node "$n" "$d" "$c" "$ch"
    done
    sleep 1
    # Fully detached (no fd tied to this ssh session); silence from /dev/zero.
    setsid pw-cat --playback --raw --format s16 --rate 48000 --channels 2 --volume 0.5 \
      -P '{ application.name="Test Player" media.name="Silent test tone" }' /dev/zero </dev/null >/tmp/os-settings-pwcat.log 2>&1 &
    echo "pid $!" >> $IDS
    sleep 2
    # A known level on the virtual devices, so the screenshot shows real values.
    sp=$(wid 'Test Speakers'); mic=$(wid 'Test Microphone')
    [ -n "$sp" ] && wpctl set-volume "$sp" 0.65 && wpctl set-default "$sp"
    [ -n "$mic" ] && wpctl set-volume "$mic" 0.40 && wpctl set-default "$mic"
    cat $IDS /tmp/os-settings-pwcat.log
    wpctl status | sed -n '/^Audio/,/^Video/p'
    ;;
  down)
    [ -f $IDS ] && while read -r kind id; do [ "$kind" = pid ] && kill "$id" 2>/dev/null && echo "stopped stream $id"; done < $IDS
    rm -f $IDS
    for d in 'Test Speakers' 'Test HDMI' 'Test Microphone'; do
      id=$(wid "$d"); [ -n "$id" ] && pw-cli destroy "$id" >/dev/null 2>&1 && echo "removed $d ($id)"
    done
    wpctl status | sed -n '/^Audio/,/^Video/p'
    ;;
esac

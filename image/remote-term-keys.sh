# Drives the os-term dev build (/tmp/os-term-dev, class os-term-dev) with keystrokes sent only to that
# window, taking screenshots along the way. Only touches its own dev instance.
export XDG_RUNTIME_DIR=/run/user/1000
export WAYLAND_DISPLAY=$(cd /run/user/1000 && ls -t | grep -E '^wayland-[0-9]+$' | head -1)
export HYPRLAND_INSTANCE_SIGNATURE=$(ls -t /run/user/1000/hypr | head -1)
chmod +x /tmp/os-term-dev
pkill -f '^/tmp/os-term-dev'; sleep 0.5
rm -f /tmp/term-k-*.png
hyprctl dispatch 'hl.dsp.exec_cmd("/tmp/os-term-dev --class os-term-dev --working-directory /tmp")' >/dev/null 2>&1
sleep 2
k() { hyprctl dispatch "hl.dsp.send_shortcut({mods=\"$1\", key=\"$2\", window=\"class:os-term-dev\"})" >/dev/null; sleep 0.15; }
t() { # type letters, digits, spaces and '-'
  local s=$1 i c
  for ((i = 0; i < ${#s}; i++)); do
    c=${s:i:1}
    case "$c" in
      " ") k "" space;;
      "-") k "" minus;;
      *) k "" "$c";;
    esac
  done
}
# Other test windows open at the same spot: raise ours (focus + z-order) right before each screenshot.
raise() { pgrep -f '^/tmp/os-term-dev' >/dev/null || return; hyprctl dispatch 'hl.dsp.focus({ window = "class:os-term-dev" })' >/dev/null 2>&1; hyprctl dispatch 'hl.dsp.window.alter_zorder({ mode = "top", window = "class:os-term-dev" })' >/dev/null 2>&1; }
shot() { sleep "${2:-0.6}"; raise; sleep 0.3; grim "/tmp/term-k-$1.png"; }
raise; sleep 0.5

t "pwd"; k "" Return; shot 1-pwd
# TR layout: '=' is Shift+0.
k "CTRL SHIFT" equal; k "CTRL SHIFT" equal; k "CTRL SHIFT" equal; shot 2-zoom
k CTRL minus; shot 2b-zoom-out
k CTRL 0; shot 3-reset
t "top"; k "" Return; shot 4-top 1.5
k "CTRL SHIFT" equal; k "CTRL SHIFT" equal; shot 5-top-zoomed 1.5
k "" q; sleep 0.4; k CTRL 0
t "nano -m"; k "" Return; sleep 0.8; t "mouse mode on"; shot 6-nano
k CTRL x; sleep 0.3; k "" n; sleep 0.4
shot 7-back
pgrep -af '^/tmp/os-term-dev' | head -2
t "exit"; k "" Return; sleep 1.2
echo "after exit:"; pgrep -af '^/tmp/os-term-dev' || echo "dev terminal gone"
ls /tmp/term-k-*.png

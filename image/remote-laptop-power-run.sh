#!/bin/bash
# Read-only: run the os-power draft once and in watch mode for 3 s (state file in a temp dir).
cat > /tmp/os-power.draft <<'DRAFT'
#!/bin/bash
# os-power: AC/battery state for the session.
#   os-power           print one line: ac=1 battery=87 charging=0   (battery=none without a system battery)
#   os-power watch     print a line now and on every change; keep $XDG_RUNTIME_DIR/os/power current
#   os-power on-battery  exit 0 on battery, 1 otherwise (no output)
# Exit codes: 0 ok, 2 usage error.
SYS=${OS_POWER_SYSFS:-/sys/class/power_supply}
POLL=${OS_POWER_POLL:-30}   # capacity is not reliably evented; AC plug/unplug is
STATE_FILE=${XDG_RUNTIME_DIR:-/run/user/$(id -u)}/os/power

read_state() {
  local ac= mains=0 now=0 full=0 cap_sum=0 cap_n=0 charging=0 discharging=0 d t
  for d in "$SYS"/*; do
    [ -r "$d/type" ] || continue
    read -r t < "$d/type"
    case $t in
      Mains|USB|USB_C|USB_PD|Wireless)
        mains=1
        [ "$(cat "$d/online" 2>/dev/null)" = 1 ] && ac=1 ;;
      Battery)
        # Skip peripheral batteries (mice, headsets): they report scope=Device.
        [ "$(cat "$d/scope" 2>/dev/null)" = Device ] && continue
        [ "$(cat "$d/present" 2>/dev/null || echo 1)" = 1 ] || continue
        if [ -r "$d/energy_full" ]; then
          now=$((now + $(cat "$d/energy_now"))); full=$((full + $(cat "$d/energy_full")))
        elif [ -r "$d/charge_full" ]; then
          now=$((now + $(cat "$d/charge_now"))); full=$((full + $(cat "$d/charge_full")))
        elif [ -r "$d/capacity" ]; then
          cap_sum=$((cap_sum + $(cat "$d/capacity"))); cap_n=$((cap_n + 1))
        fi
        case $(cat "$d/status" 2>/dev/null) in
          Charging) charging=1 ;;
          Discharging) discharging=1 ;;
        esac ;;
    esac
  done
  local battery=none
  if [ "$full" -gt 0 ]; then battery=$(( (now * 100 + full / 2) / full ))
  elif [ "$cap_n" -gt 0 ]; then battery=$(( cap_sum / cap_n )); fi
  [ "$battery" != none ] && [ "$battery" -gt 100 ] && battery=100
  # No AC adapter node (some firmwares, USB-C only): infer from the battery; no battery at all means AC.
  if [ -z "$ac" ]; then
    if [ "$battery" = none ] || { [ "$mains" = 0 ] && [ "$discharging" = 0 ]; }; then ac=1; else ac=0; fi
  fi
  echo "ac=$ac battery=$battery charging=$charging"
}

publish() {
  mkdir -p "${STATE_FILE%/*}"
  echo "$1" > "$STATE_FILE.tmp" && mv -f "$STATE_FILE.tmp" "$STATE_FILE"
}

watch_state() {
  local last= line monitor
  # Wake on power_supply uevents (instant AC plug/unplug) or after POLL seconds (capacity drift).
  coproc EVENTS { exec udevadm monitor --udev --subsystem-match=power_supply 2>/dev/null; }
  monitor=$EVENTS_PID
  trap 'rm -f "$STATE_FILE"; kill "$monitor" 2>/dev/null' EXIT
  trap 'exit 0' TERM INT HUP
  while true; do
    line=$(read_state)
    if [ "$line" != "$last" ]; then
      echo "$line"; publish "$line"; last=$line
    fi
    if [ -n "${EVENTS_PID:-}" ]; then
      read -r -t "$POLL" -u "${EVENTS[0]}" _ || { [ $? -le 128 ] && sleep "$POLL"; }
      # Drain the burst of lines one event produces.
      while read -r -t 0.2 -u "${EVENTS[0]}" _; do :; done
    else
      sleep "$POLL"
    fi
  done
}

case ${1:-} in
  "") read_state ;;
  watch) watch_state ;;
  on-battery) [[ $(read_state) == ac=0* ]] ;;
  *) echo "usage: os-power [watch|on-battery]" >&2; exit 2 ;;
esac
DRAFT
bash /tmp/os-power.draft; echo "rc=$?"; bash /tmp/os-power.draft on-battery; echo "on-battery rc=$?"
export XDG_RUNTIME_DIR=$(mktemp -d); timeout 3 bash /tmp/os-power.draft watch; echo "watch rc=$?"; ls -A $XDG_RUNTIME_DIR/os; pgrep -af "udevadm monitor" || echo "no leftover monitor"; command -v systemd-ac-power && systemd-ac-power -v

#!/bin/bash
# Read-only: what power information does this machine expose?
echo "== power_supply"
for d in /sys/class/power_supply/*; do
  [ -e "$d" ] || { echo "(none)"; break; }
  echo "-- $d"
  for f in type online status capacity scope present; do
    [ -r "$d/$f" ] && echo "  $f=$(cat "$d/$f")"
  done
done
echo "== tools"
for c in udevadm upower acpi systemd-inhibit loginctl busctl; do printf '%s: %s\n' "$c" "$(command -v $c || echo missing)"; done
echo "== logind"
loginctl show-session "$XDG_SESSION_ID" -p IdleHint -p LockedHint 2>/dev/null
grep -E '^(HandleLid|IdleAction)' /etc/systemd/logind.conf /etc/systemd/logind.conf.d/*.conf 2>/dev/null
echo "== runtime dir: ${XDG_RUNTIME_DIR:-unset}"
ls -ld "${XDG_RUNTIME_DIR:-/nonexistent}" 2>/dev/null
echo "== udev power_supply rules"
grep -rl power_supply /usr/lib/udev/rules.d /etc/udev/rules.d 2>/dev/null
echo "== timeout probe: udevadm monitor 2s"
timeout 2 udevadm monitor --udev --subsystem-match=power_supply 2>&1 | head -5
echo "== lid"
ls /proc/acpi/button/lid 2>/dev/null; cat /proc/acpi/button/lid/*/state 2>/dev/null

#!/bin/bash
# Tests for os-power (the state line, the mode, on-battery, report) against a fake sysfs.
# Run: bash image/test-os-power.sh
set -u
HERE=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
BIN=$HERE/rootfs/usr/bin/os-power
FAILS=0
T=$(mktemp -d)
trap 'rm -rf "$T"' EXIT

ok()  { echo "PASS: $1"; }
bad() { echo "FAIL: $1"; FAILS=$((FAILS + 1)); }
eq()  { if [ "$2" = "$3" ]; then ok "$1"; else bad "$1 (got '$2', want '$3')"; fi; }

bash -n "$BIN" && ok "bash -n" || bad "bash -n"

# A laptop on battery at 50 %, drawing 7.4 W; an Intel iGPU (boot) and a sleeping NVIDIA dGPU.
PS=$T/ps; SYSR=$T/sys; DBG=$T/debug
mkdir -p "$PS/AC" "$PS/BAT0" "$PS/hidpp_battery_0"
echo Mains > "$PS/AC/type"; echo 0 > "$PS/AC/online"
echo Battery > "$PS/BAT0/type"; echo Discharging > "$PS/BAT0/status"
echo 50000000 > "$PS/BAT0/energy_now"; echo 100000000 > "$PS/BAT0/energy_full"; echo 7400000 > "$PS/BAT0/power_now"
# A mouse battery: never counted.
echo Battery > "$PS/hidpp_battery_0/type"; echo Device > "$PS/hidpp_battery_0/scope"; echo 5 > "$PS/hidpp_battery_0/capacity"
mkdir -p "$SYSR/class/powercap/intel-rapl:0" "$SYSR/class/powercap/intel-rapl:1"
echo package-0 > "$SYSR/class/powercap/intel-rapl:0/name"; echo 1000000 > "$SYSR/class/powercap/intel-rapl:0/energy_uj"
echo 262143328850 > "$SYSR/class/powercap/intel-rapl:0/max_energy_range_uj"
# Not readable as a user: no energy_uj.
echo psys > "$SYSR/class/powercap/intel-rapl:1/name"
mkdir -p "$SYSR/drivers/i915" "$SYSR/drivers/nvidia"
for c in card0 card1; do mkdir -p "$SYSR/class/drm/$c/device/power"; done
mkdir -p "$SYSR/class/drm/card0-eDP-1"
echo 0x8086 > "$SYSR/class/drm/card0/device/vendor"; echo 0x46a6 > "$SYSR/class/drm/card0/device/device"; echo 1 > "$SYSR/class/drm/card0/device/boot_vga"
echo active > "$SYSR/class/drm/card0/device/power/runtime_status"; echo 5000 > "$SYSR/class/drm/card0/device/power/runtime_active_time"
ln -s "$SYSR/drivers/i915" "$SYSR/class/drm/card0/device/driver"
echo 0x10de > "$SYSR/class/drm/card1/device/vendor"; echo 0x25a2 > "$SYSR/class/drm/card1/device/device"; echo 0 > "$SYSR/class/drm/card1/device/boot_vga"
echo suspended > "$SYSR/class/drm/card1/device/power/runtime_status"; echo 120 > "$SYSR/class/drm/card1/device/power/runtime_active_time"
ln -s "$SYSR/drivers/nvidia" "$SYSR/class/drm/card1/device/driver"
mkdir -p "$SYSR/devices/system/cpu/cpu0/cpufreq" "$SYSR/firmware/acpi"
echo balance_power > "$SYSR/devices/system/cpu/cpu0/cpufreq/energy_performance_preference"
echo low-power > "$SYSR/firmware/acpi/platform_profile"
mkdir -p "$DBG/dri/0"
printf 'Sink support: yes [0x03]\nPSR mode: PSR2 enabled\nSource PSR status: DEEP_SLEEP [0x80310030]\n' > "$DBG/dri/0/i915_edp_psr_status"
cat > "$T/monitors.json" <<'JSON'
[{"name":"eDP-1","width":2560,"height":1600,"refreshRate":165.00400,"vrr":false,"availableModes":["2560x1600@165.00Hz","2560x1600@60.00Hz"]}]
JSON

export OS_POWER_SYSFS=$PS OS_POWER_SYSROOT=$SYSR OS_POWER_DEBUGFS=$DBG OS_POWER_MONITORS=$T/monitors.json
export OS_POWER_PROFILE=balanced OS_POWER_NO_BACKDROP=1 OS_POWER_INTERVAL=0
export XDG_RUNTIME_DIR=$T/run
mkdir -p "$XDG_RUNTIME_DIR"

eq "state line on battery" "$(bash "$BIN")" "ac=0 battery=50 charging=0 mode=battery"
eq "mode from sysfs without the watcher" "$(bash "$BIN" mode)" battery
bash "$BIN" on-battery && ok "on-battery" || bad "on-battery"

echo 15000000 > "$PS/BAT0/energy_now"
eq "low at 15 %" "$(bash "$BIN" mode)" low

# The watcher's mode wins over sysfs (its hysteresis keeps battery until 25 %... or it is plugged in).
mkdir -p "$XDG_RUNTIME_DIR/os"
echo "ac=1 battery=15 charging=1 mode=ac since=1" > "$XDG_RUNTIME_DIR/os/power"
eq "the watcher's mode" "$(bash "$BIN" mode)" ac
bash "$BIN" on-battery && bad "on-battery follows the watcher" || ok "on-battery follows the watcher"
rm -f "$XDG_RUNTIME_DIR/os/power"
echo 50000000 > "$PS/BAT0/energy_now"

# Plugged in, no AC node: inferred from a battery that does not discharge.
rm -rf "$PS/AC"; echo Charging > "$PS/BAT0/status"
eq "AC inferred" "$(bash "$BIN")" "ac=1 battery=50 charging=1 mode=ac"
mkdir -p "$PS/AC"; echo Mains > "$PS/AC/type"; echo 0 > "$PS/AC/online"; echo Discharging > "$PS/BAT0/status"

J=$(bash "$BIN" report --seconds 2 --json)
if echo "$J" | jq -e . >/dev/null 2>&1; then ok "report json parses"; else bad "report json parses: $J"; fi
eq "report draw mean" "$(echo "$J" | jq -r .draw_mw.mean)" 7400
eq "report draw p95" "$(echo "$J" | jq -r .draw_mw.p95)" 7400
eq "report mode" "$(echo "$J" | jq -r .mode)" battery
eq "report rapl package" "$(echo "$J" | jq -r '.rapl[] | select(.name == "package-0") | .watts')" 0.00
eq "report rapl unreadable is null" "$(echo "$J" | jq -r '.rapl[] | select(.name == "psys") | .watts')" null
eq "report gpus (connectors skipped)" "$(echo "$J" | jq -r '[.gpus[].card] | join(",")')" "card0,card1"
eq "report dGPU asleep" "$(echo "$J" | jq -r '.gpus[] | select(.driver == "nvidia") | .status')" suspended
eq "report iGPU boot" "$(echo "$J" | jq -r '.gpus[] | select(.driver == "i915") | .boot_vga')" true
eq "report refresh" "$(echo "$J" | jq -r '.monitors[0].refresh | floor')" 165
eq "report psr" "$(echo "$J" | jq -r '.psr[0]')" "i915 Sink support: yes [0x03]"
eq "report epp" "$(echo "$J" | jq -r .epp)" balance_power
eq "report platform" "$(echo "$J" | jq -r .platform_profile)" low-power
eq "report profile" "$(echo "$J" | jq -r .profile)" balanced
eq "report backdrop without one" "$(echo "$J" | jq -r .backdrop_fps)" null

TXT=$(bash "$BIN" report --seconds 1)
echo "$TXT" | grep -q "draw      mean 7400 mW" && ok "text draw" || bad "text draw: $TXT"
echo "$TXT" | grep -q "psys: unreadable (run as root)" && ok "text rapl unreadable" || bad "text rapl unreadable"
echo "$TXT" | grep -q "card0 8086:46a6 i915 (boot): active" && ok "text gpu" || bad "text gpu: $TXT"
echo "$TXT" | grep -q "eDP-1 2560x1600 @ 165 Hz" && ok "text display" || bad "text display: $TXT"

# Plugged in the draw is not a measurement.
echo 1 > "$PS/AC/online"
eq "no draw plugged in" "$(bash "$BIN" report --seconds 0 --json | jq -r .draw_mw.mean)" null
bash "$BIN" report --seconds x >/dev/null 2>&1; eq "bad seconds is a usage error" "$?" 2

echo
[ "$FAILS" = 0 ] && echo "all passed" || { echo "$FAILS failed"; exit 1; }

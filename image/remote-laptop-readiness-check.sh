#!/bin/bash
# Read-only: run the new os-session GPU detection and os-power against the real /sys (temp copies in /tmp, no session changes).
cat > /tmp/os-session.test <<'OS_SESSION_EOF'
#!/bin/bash
# OS session: runs Hyprland (or cage) + os-shell in a loop.
# - Restarts the compositor if it exits (deploy = replace the binary + kill os-shell).
# - After repeated fast crashes, falls back to software rendering (lavapipe + pixman).
# - Picks the GPUs once per start: on hybrid laptops everything renders on the panel GPU
#   and the discrete GPU stays asleep until a program is started with prime-run.
# - Runs the os-power watcher, which keeps $XDG_RUNTIME_DIR/os/power current.
#   os-session gpu   print the GPU decision and exit (OS_SYSFS=<dir> tests it against a fake sysfs).
STATE_DIR=$HOME/.local/state
LOG=$STATE_DIR/os-shell.log
MODE_FILE=$STATE_DIR/render-mode
RUN_DIR=${XDG_RUNTIME_DIR:-/run/user/$(id -u)}/os
SYSFS=${OS_SYSFS:-/sys}
NVIDIA=0x10de

log() { echo "[os-session $(date '+%F %T')] $*" >> "$LOG"; }

# ---------------------------------------------------------------- GPU detection

# Wait (max 5 s) until every PCI display device has a driver and a DRM node.
# GPU modules load from the root filesystem through udev, so tty1 autologin can get here first.
# A device that never binds (an NVIDIA card the driver does not support) only costs the timeout.
wait_for_gpus() {
  local i d pending
  for i in $(seq 50); do
    pending=0
    for d in "$SYSFS"/bus/pci/devices/*; do
      [[ $(cat "$d/class" 2>/dev/null) == 0x03* ]] || continue
      [ -e "$d/driver" ] && compgen -G "$d/drm/card*" >/dev/null || pending=1
    done
    [ "$pending" = 0 ] && return 0
    sleep 0.1
  done
  return 1
}

# Print the DRM cards that sit on a PCI device, one name per line (card0, card1, ...).
# Skips connectors (card1-eDP-1) and non-PCI cards (simpledrm, hyperv_drm).
pci_cards() {
  local c
  for c in "$SYSFS"/class/drm/card*; do
    [[ ${c##*/} == *-* ]] && continue
    [ "$(basename "$(readlink -f "$c/device/subsystem")")" = pci ] && echo "${c##*/}"
  done
}

attr() { cat "$SYSFS/class/drm/$1/device/$2" 2>/dev/null; }

# True if the card drives the built-in panel.
has_panel() { compgen -G "$SYSFS/class/drm/$1-eDP-*" >/dev/null || compgen -G "$SYSFS/class/drm/$1-LVDS-*" >/dev/null || compgen -G "$SYSFS/class/drm/$1-DSI-*" >/dev/null; }

# True if a monitor is plugged into one of the card's outputs.
# The status attribute holds the last probe result, so reading it does not wake the GPU.
has_monitor() { grep -qx connected "$SYSFS/class/drm/$1"-*/status 2>/dev/null; }

# The card that should render everything: the panel GPU, else the firmware's boot GPU, else the first card.
primary_card() {
  local c
  for c in "$@"; do has_panel "$c" && { echo "$c"; return; }; done
  for c in "$@"; do [ "$(attr "$c" boot_vga)" = 1 ] && { echo "$c"; return; }; done
  echo "$1"
}

# Decide the GPU setup and fill GPU_ENV (session-wide) and GPU_UI_ENV (os-shell and os-backdrop only).
# kind: none (VM / software only), single, hybrid, nvidia (NVIDIA renders the session).
detect_gpus() {
  local cards primary c devices vendor
  GPU_ENV=() GPU_UI_ENV=() GPU_KIND=none
  wait_for_gpus || log "gpu: a display device has no driver after 5 s (unsupported GPU?)"
  mapfile -t cards < <(pci_cards)
  [ "${#cards[@]}" = 0 ] && return
  primary=$(primary_card "${cards[@]}")
  vendor=$(attr "$primary" vendor)

  if [ "$vendor" = $NVIDIA ]; then
    GPU_KIND=nvidia
  elif [ "${#cards[@]}" -gt 1 ]; then
    GPU_KIND=hybrid
  else
    GPU_KIND=single
  fi

  # Hyprland: the primary card renders; other cards are opened only when a monitor is plugged into them,
  # so an idle discrete GPU is never touched (a monitor plugged in later needs a session restart).
  if [ "${#cards[@]}" -gt 1 ] && [ -z "${AQ_DRM_DEVICES:-}" ]; then
    devices=/dev/dri/$primary
    for c in "${cards[@]}"; do
      [ "$c" != "$primary" ] && has_monitor "$c" && devices+=:/dev/dri/$c
    done
    GPU_ENV+=("AQ_DRM_DEVICES=$devices")
  fi

  case $GPU_KIND in
    hybrid)
      # GPUI and the backdrop pick this adapter first (4 hex digits of the PCI device id).
      GPU_ENV+=("ZED_DEVICE_ID=$(attr "$primary" device | sed 's/^0x//')")
      GPU_ENV+=("OS_UI_GPU=$(attr "$primary" vendor | sed 's/^0x//'):$(attr "$primary" device | sed 's/^0x//')")
      # Hide the NVIDIA drivers from the UI processes so enumerating adapters does not wake the dGPU.
      for c in "${cards[@]}"; do
        if [ "$(attr "$c" vendor)" = $NVIDIA ]; then
          GPU_UI_ENV+=("VK_LOADER_DRIVERS_DISABLE=nvidia*,nouveau*")
          GPU_UI_ENV+=("__EGL_VENDOR_LIBRARY_FILENAMES=/usr/share/glvnd/egl_vendor.d/50_mesa.json")
          break
        fi
      done ;;
    nvidia)
      # XWayland GLX and VA-API video decode on the NVIDIA driver.
      GPU_ENV+=("__GLX_VENDOR_LIBRARY_NAME=nvidia")
      if [ -e /usr/lib/dri/nvidia_drv_video.so ]; then
        GPU_ENV+=("LIBVA_DRIVER_NAME=nvidia" "NVD_BACKEND=direct")
      fi ;;
  esac
}

# Print the decision (for logs and `os-session gpu`).
describe_gpus() {
  local c
  echo "kind=$GPU_KIND"
  for c in $(pci_cards); do
    echo "card=$c vendor=$(attr "$c" vendor) device=$(attr "$c" device) driver=$(basename "$(readlink "$SYSFS/class/drm/$c/device/driver")") boot_vga=$(attr "$c" boot_vga) panel=$(has_panel "$c" && echo 1 || echo 0)"
  done
  for c in "${GPU_ENV[@]}"; do echo "env $c"; done
  for c in "${GPU_UI_ENV[@]}"; do echo "ui-env $c"; done
}

# Export the session-wide variables and write the UI-only ones to $RUN_DIR/gpu-ui.env
# (sourced by whatever starts os-shell / os-backdrop; must not leak into apps, or prime-run loses NVIDIA).
apply_gpus() {
  local kv
  for kv in "${GPU_ENV[@]}"; do export "${kv?}"; done
  mkdir -p "$RUN_DIR"
  : > "$RUN_DIR/gpu-ui.env"
  for kv in "${GPU_UI_ENV[@]}"; do printf 'export %q\n' "$kv" >> "$RUN_DIR/gpu-ui.env"; done
  describe_gpus | sed 's/^/gpu: /' | while read -r line; do log "$line"; done
}

if [ "${1:-}" = gpu ]; then
  LOG=/dev/null
  detect_gpus
  describe_gpus
  exit 0
fi

# ---------------------------------------------------------------- session

mkdir -p "$STATE_DIR"

export XKB_DEFAULT_LAYOUT=tr
# CLI login flows (claude, codex, opencode) open a browser via xdg-open; inside cage Firefox comes to the front.
export BROWSER=firefox
export MOZ_ENABLE_WAYLAND=1
export PATH="$HOME/.npm-global/bin:$PATH"
# The OS's OpenCode config (model + permissions): critical/destructive commands require approval in the shell.
export OPENCODE_CONFIG=/etc/os/opencode.json
# The user's API keys (mode 600, readable only by this user).
if [ -f "$HOME/.config/os/secrets.env" ]; then
  set -a; . "$HOME/.config/os/secrets.env"; set +a
fi
export RUST_LOG=${RUST_LOG:-info}

detect_gpus
apply_gpus

# AC/battery state for the shell; lives as long as the session, across compositor restarts.
/usr/local/bin/os-power watch >/dev/null 2>>"$LOG" &
POWER_PID=$!
trap 'kill "$POWER_PID" 2>/dev/null' EXIT

LVP_ICD=$(ls /usr/share/vulkan/icd.d/lvp_icd.*.json 2>/dev/null | head -1)
mode=${OS_RENDER:-gpu}
fast_fails=0

while true; do
  # Truncate the log if it exceeds 5 MB.
  [ -f "$LOG" ] && [ "$(stat -c %s "$LOG")" -gt 5242880 ] && tail -c 1048576 "$LOG" > "$LOG.tmp" && mv "$LOG.tmp" "$LOG"

  if [ "$mode" = software ]; then
    export VK_DRIVER_FILES=$LVP_ICD
    export WLR_RENDERER=pixman
  else
    unset VK_DRIVER_FILES WLR_RENDERER
  fi
  echo "$mode" > "$MODE_FILE"
  export OS_RENDER_MODE=$mode
  log "starting (render=$mode)"

  start=$(date +%s)
  compositor=${OS_COMPOSITOR:-hyprland}
  if [ "$compositor" = hyprland ] && command -v Hyprland >/dev/null && [ "$fast_fails" -lt 2 ]; then
    # Create the user files that Hyprland sources if they are missing (otherwise an error banner appears).
    mkdir -p "$HOME/.config/hypr" "$HOME/.config/os"
    [ -f "$HOME/.config/hypr/user.lua" ] || echo "-- Your personal Hyprland additions (Lua)" > "$HOME/.config/hypr/user.lua"
    log "compositor: hyprland"
    Hyprland --config /etc/os/hypr/hyprland.lua >> "$LOG" 2>&1
  else
    log "compositor: cage"
    cage -s -- /usr/local/bin/os-shell-start >> "$LOG" 2>&1
  fi
  rc=$?
  dur=$(( $(date +%s) - start ))
  log "exited rc=$rc duration=${dur}s"

  if [ "$dur" -lt 10 ]; then
    fast_fails=$((fast_fails + 1))
  else
    fast_fails=0
  fi

  if [ "$mode" = gpu ] && [ "$fast_fails" -ge 2 ]; then
    log "crashed repeatedly with GPU, switching to software rendering"
    mode=software
    fast_fails=0
  elif [ "$fast_fails" -ge 4 ]; then
    log "does not start with software rendering either, staying in the terminal"
    echo "os-shell failed to start. Log: $LOG  (to retry: os-session)"
    exit 1
  fi
  sleep 1
done
OS_SESSION_EOF
cat > /tmp/os-power.test <<'OS_POWER_EOF'
#!/bin/bash
# os-power: AC/battery state for the session.
#   os-power           print one line: ac=1 battery=87 charging=0   (battery=none without a system battery)
#   os-power watch     print a line now and on every change; keep $XDG_RUNTIME_DIR/os/power current
#   os-power on-battery  exit 0 on battery, 1 otherwise (no output)
# Exit codes: 0 ok, 2 usage error.
SYS=${OS_POWER_SYSFS:-/sys/class/power_supply}
POLL=${OS_POWER_POLL:-30}   # capacity is not reliably evented; AC plug/unplug is
STATE_FILE=${XDG_RUNTIME_DIR:-/run/user/$(id -u)}/os/power

# A sysfs number, 0 if unreadable (some batteries fail reads while switching state).
num() { local v; v=$(cat "$1" 2>/dev/null); [[ $v =~ ^[0-9]+$ ]] && echo "$v" || echo 0; }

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
        if [ -r "$d/energy_now" ] && [ -r "$d/energy_full" ]; then
          now=$((now + $(num "$d/energy_now"))); full=$((full + $(num "$d/energy_full")))
        elif [ -r "$d/charge_now" ] && [ -r "$d/charge_full" ]; then
          now=$((now + $(num "$d/charge_now"))); full=$((full + $(num "$d/charge_full")))
        elif [ -r "$d/capacity" ]; then
          cap_sum=$((cap_sum + $(num "$d/capacity"))); cap_n=$((cap_n + 1))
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
OS_POWER_EOF
echo "== os-session gpu"; time bash /tmp/os-session.test gpu
echo "== os-power"; bash /tmp/os-power.test; echo "rc=$?"
bash /tmp/os-power.test on-battery; echo "on-battery rc=$?"
echo "== watch 3 s (temp runtime dir)"
D=$(mktemp -d); XDG_RUNTIME_DIR=$D timeout 3 bash /tmp/os-power.test watch; echo "rc=$? leftover=$(ls -A $D/os 2>/dev/null)"; rm -rf "$D"
pgrep -af "udevadm monitor" || echo "no stray udevadm"
echo "== nvidia params / pm rules"
modinfo -p nvidia 2>/dev/null | grep -E "UseKernelSuspendNotifiers|DynamicPowerManagement" | cut -c1-100
modinfo -p nvidia_drm 2>/dev/null | grep -E "^(modeset|fbdev)" | cut -c1-80
ls /usr/lib/udev/rules.d | grep -i nvidia
grep -l "power/control" /usr/lib/udev/rules.d/*nvidia* 2>/dev/null || echo "no nvidia power/control udev rule"
ls /usr/share/glvnd/egl_vendor.d/
rm -f /tmp/os-session.test /tmp/os-power.test

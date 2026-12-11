#!/bin/bash
# record.sh: a clean recording of the whole screen for the showcase: 60 fps, no recording dot, no
# audio unless asked, to ~/Videos/showcase-<timestamp>.mp4.
#
#   record.sh start [--audio] [--engine gpu|wf]   start recording the focused monitor
#   record.sh stop                                stop, and print the file
#   record.sh toggle [--audio]                    start or stop (bind it to a key in Settings > Keyboard)
#   record.sh status                              recording or not, and the file
#
# --audio records the desktop's sound (the default output), never the microphone.
# The recorder is gpu-screen-recorder (the GPU encodes), else wf-recorder (the CPU encodes); a
# gpu-screen-recorder that cannot start (no hardware encoder, in some VMs) hands over to wf-recorder.
# SHOWCASE_MONITOR=<name> records that monitor instead of the focused one.
# Run it with bash; it works from a read-only or noexec folder (bash /mnt/drop/showcase-kit/record.sh status).
if [ -z "${BASH_VERSION:-}" ]; then
  echo "record: run this with bash: bash record.sh ..." >&2
  exit 2
fi
set -eu

die() { printf 'record: %s\n' "$*" >&2; exit 1; }
say() { printf '%s\n' "$*"; }

[ "$(id -u)" != 0 ] || die "run this as the normal user"
[ -n "${HOME:-}" ] && [ -d "$HOME" ] || die "HOME is not a folder"
H=${HOME%/}

if [ -n "${XDG_RUNTIME_DIR:-}" ] && [ -d "$XDG_RUNTIME_DIR" ]; then
  RUN=$XDG_RUNTIME_DIR/os-showcase
else
  RUN=$H/.local/state/os-showcase/rec
fi
OUT_DIR=$H/Videos

alive() { [ -n "${1:-}" ] && kill -0 "$1" 2> /dev/null; }

# The recorder's pid when one of ours runs, else nothing.
current_pid() {
  local pid
  [ -f "$RUN/rec.pid" ] || return 1
  pid=$(head -n 1 "$RUN/rec.pid")
  [[ "$pid" =~ ^[0-9]+$ ]] && alive "$pid" || return 1
  printf '%s\n' "$pid"
}

# The focused monitor's name (Hyprland), or SHOWCASE_MONITOR, or nothing.
monitor() {
  if [ -n "${SHOWCASE_MONITOR:-}" ]; then printf '%s\n' "$SHOWCASE_MONITOR"; return 0; fi
  if [ -n "${HYPRLAND_INSTANCE_SIGNATURE:-}" ] && command -v hyprctl > /dev/null && command -v jq > /dev/null; then
    hyprctl monitors -j 2> /dev/null | jq -r '[.[] | select(.focused)][0].name // empty' 2> /dev/null || :
  fi
}

# Starts ENGINE in the background, writing FILE; prints its pid once it still runs after a moment.
launch() { # ENGINE FILE MONITOR AUDIO(0|1) [FRAMERATE_FLAG(0|1)]
  local engine=$1 file=$2 mon=$3 audio=$4 rate=${5:-1} args=() sink pid
  case $engine in
    gpu-screen-recorder)
      args=(-w "${mon:-screen}" -f 60 -c mp4 -q very_high -cursor yes -o "$file")
      [ "$audio" = 1 ] && args+=(-a default_output)
      ;;
    wf-recorder)
      [ -n "$mon" ] && args+=(-o "$mon")
      [ "$rate" = 1 ] && args+=(-r 60)
      args+=(-c libx264 -p preset=veryfast -p crf=18 -f "$file")
      if [ "$audio" = 1 ]; then
        sink=$(pactl get-default-sink 2> /dev/null || :)
        [ -n "$sink" ] && args+=("--audio=$sink.monitor") || say "record: no default output found, recording without sound" >&2
      fi
      ;;
  esac
  rm -f -- "$file"
  setsid "$engine" "${args[@]}" < /dev/null > "$RUN/rec.log" 2>&1 &
  pid=$!
  sleep 1.5
  alive "$pid" || return 1
  printf '%s\n' "$pid"
}

cmd_start() {
  local audio=0 want="" engine="" file pid mon free
  while [ $# -gt 0 ]; do
    case $1 in
      --audio) audio=1 ;;
      --engine) [ $# -ge 2 ] || die "--engine gpu|wf"; want=$2; shift ;;
      *) die "unknown option $1" ;;
    esac
    shift
  done
  if pid=$(current_pid); then die "already recording (pid $pid) to $(cat "$RUN/rec.file")"; fi
  mkdir -p "$RUN" "$OUT_DIR"
  free=$(df -Pk "$OUT_DIR" | awk 'NR == 2 { print int($4 / 1048576) }')
  [ "${free:-0}" -ge 2 ] || die "less than 2 GiB free in $OUT_DIR"
  file=$OUT_DIR/showcase-$(date +%Y%m%d-%H%M%S).mp4
  [ ! -e "$file" ] || die "$file exists; wait a second"
  mon=$(monitor)
  case $want in
    "") ;;
    gpu) command -v gpu-screen-recorder > /dev/null || die "gpu-screen-recorder is not installed" ;;
    wf) command -v wf-recorder > /dev/null || die "wf-recorder is not installed" ;;
    *) die "--engine gpu|wf" ;;
  esac
  if [ "$want" != wf ] && command -v gpu-screen-recorder > /dev/null; then
    if pid=$(launch gpu-screen-recorder "$file" "$mon" "$audio"); then engine=gpu-screen-recorder; fi
    if [ -z "$engine" ]; then
      say "record: gpu-screen-recorder did not start ($(tail -n 1 "$RUN/rec.log" 2> /dev/null))" >&2
      [ "$want" = gpu ] && die "see $RUN/rec.log"
    fi
  fi
  if [ -z "$engine" ] && command -v wf-recorder > /dev/null; then
    if pid=$(launch wf-recorder "$file" "$mon" "$audio" 1); then
      engine=wf-recorder
    elif pid=$(launch wf-recorder "$file" "$mon" "$audio" 0); then
      # An older wf-recorder without a constant frame rate (-r): it records at the screen's rate.
      engine=wf-recorder
    fi
  fi
  [ -n "$engine" ] || die "no recorder could start (see $RUN/rec.log)"
  printf '%s\n' "$pid" > "$RUN/rec.pid"
  printf '%s\n' "$file" > "$RUN/rec.file"
  printf '%s\n' "$engine" > "$RUN/rec.engine"
  say "recording ${mon:-the screen} with $engine$([ "$audio" = 1 ] && echo ', desktop sound' || echo ', no sound') to $file"
  say "stop with: record.sh stop"
}

cmd_stop() {
  local pid file size
  pid=$(current_pid) || die "not recording"
  file=$(cat "$RUN/rec.file")
  kill -INT "$pid"
  # The recorder closes the file on SIGINT; one that hangs is stopped after 20 s.
  for _ in $(seq 100); do alive "$pid" || break; sleep 0.2; done
  if alive "$pid"; then kill -TERM "$pid" 2> /dev/null || :; sleep 1; fi
  rm -f -- "$RUN/rec.pid"
  [ -s "$file" ] || die "the recording is empty (see $RUN/rec.log)"
  size=$(du -h "$file" | cut -f1)
  if command -v ffprobe > /dev/null; then
    say "saved $(ffprobe -v error -show_entries format=duration -of default=nw=1:nk=1 "$file" | cut -d. -f1) s, $size"
  else
    say "saved $size"
  fi
  say "$file"
}

cmd_status() {
  local pid
  if pid=$(current_pid); then
    say "recording (pid $pid, $(cat "$RUN/rec.engine")) to $(cat "$RUN/rec.file")"
  else
    say "not recording"
  fi
}

case ${1:-} in
  start) shift; cmd_start "$@" ;;
  stop) cmd_stop ;;
  toggle) shift; if current_pid > /dev/null; then cmd_stop; else cmd_start "$@"; fi ;;
  status) cmd_status ;;
  *) sed -n '2,14p' "$0" | sed 's/^# \{0,1\}//'; exit 2 ;;
esac

#!/bin/bash
# prep.sh: stages the showcase demo on the target machine and puts everything back afterwards.
# Run it as the normal user, from a terminal inside the desktop session, with bash (it works from a
# read-only or noexec folder such as the USB drive: bash /mnt/drop/showcase-kit/prep.sh check).
#
#   prep.sh backup    saves everything stage touches into ~/.local/state/os-showcase/backup-<timestamp>/
#   prep.sh stage     seeds the demo data (refuses to run without a backup that is not staged yet)
#   prep.sh restore   puts the newest backup back and removes what stage created (its manifest)
#   prep.sh check     the pre-flight list: prints what is not ready (exit 1 when something is not)
#
# SHOWCASE_THEME=paper|graphite|signal picks the theme stage starts in (default: paper).
#
# What stage writes, and the code that reads it:
#   ~/showcase/demo-app/                    a tiny Node project with tests (the agent runs them; scene 4)
#   ~/Videos/Showcase, ~/Pictures/Showcase  clips and stills made with ffmpeg's test sources (Cutter)
#   ~/.local/share/os/calendar.ics          demo events this week (os-calendar sources.rs reads it);
#                                           when that file already exists: ~/.local/share/os/showcase-calendar/
#                                           plus ~/.config/khal/config (sources.rs reads khal's `path`
#                                           entries), only when there is no khal config yet
#   ~/artifacts/ws-work-welcome/            Home's starter Welcome note, moved into the backup for the shoot
#                                           (its 3x2 cell holds the demo tiles); restore moves it back
#   ~/artifacts/showcase-*/                 Home's demo tiles, made through `os-mcp tool tile_kit` on
#                                           workspace "work" at fixed cells under the starter's top row
#   ~/.local/share/os/collections/showcase_board.*   the board's cards (os-collections, `collection_upsert`)
#   ~/.config/os/settings.json              "theme" (through `os-settings theme`), "performance": "balanced"
#                                           (Turbo off), "reduce_motion": false, "dock_scale": 1.0
#   the shell's notifications               `/notify-clear` and `/notify-dnd on` through `os-ctl say`
#
# It never reads or writes API keys or the provider config, never installs anything and never deletes a
# path that is not one of the demo's own (see deletable below).
if [ -z "${BASH_VERSION:-}" ]; then
  echo "prep: run this with bash: bash prep.sh ..." >&2
  exit 2
fi
set -eu

die() { printf 'prep: %s\n' "$*" >&2; exit 1; }
warn() { printf 'prep: %s\n' "$*" >&2; }
say() { printf '%s\n' "$*"; }

[ "$(id -u)" != 0 ] || die "run this as the normal user, not as root"
[ -n "${HOME:-}" ] && [ -d "$HOME" ] || die "HOME is not a folder"
case $HOME in
  / | /root | *[[:space:]]* | *..* | *[[:cntrl:]]* | *"|"*) die "refusing to work with HOME=$HOME" ;;
esac
H=${HOME%/}
case $H in /*) ;; *) die "HOME must be an absolute path" ;; esac

ROOT=$H/.local/state/os-showcase
START_THEME=${SHOWCASE_THEME:-paper}
case $START_THEME in paper | graphite | signal) ;; *) die "SHOWCASE_THEME must be paper, graphite or signal" ;; esac

# Files stage may change or create, relative to HOME. backup copies each one, or notes it was absent;
# restore copies each one back, or removes it when it was absent.
FILES='.config/os/settings.json
.config/os/theme.toml
.config/khal/config
.local/share/os/calendar.ics
.local/share/os/memory/memories.jsonl
.local/share/os/collections/.journal.jsonl
.local/state/os/day-notes.json
.local/state/os-shell/notifications.json
.local/state/os-shell/reminders.json
.local/state/os-shell/approved-commands.json
.local/state/os/workspaces/seeded.json
artifacts/.layout.json
artifacts/.keep.json
artifacts/.intents.json'

# Home's starter tiles (/etc/os/workspaces/work.toml [[tiles.seed]], placed once by `os-mcp seed-tiles`,
# which records each id in seeded.json above so a removed one never comes back). Stage moves the ones
# in HIDE into the backup and restore moves them back; the others stay on screen. The demo tiles go in
# the cells the hidden ones leave (see stage_tiles).
STARTER='ws-work-clock ws-work-cpu ws-work-guide ws-work-welcome'
HIDE='ws-work-welcome'

# Folders whose absence backup notes: restore removes them again when they are empty.
DIRS='showcase
Videos
Pictures
artifacts
.config/os
.config/khal
.local/share/os
.local/share/os/collections
.local/share/os/memory
.local/state/os
.local/state/os/workspaces
.local/state/os-shell'

# The demo's own places: the only paths stage records as whole trees and restore may delete with rm -r.
deletable() {
  case $1 in *..* | *[[:cntrl:]]* | *//*) return 1 ;; esac
  case $1 in
    "$H/showcase/demo-app" | "$H/Videos/Showcase" | "$H/Pictures/Showcase") return 0 ;;
    "$H/artifacts/showcase-"[a-z]*) return 0 ;;
    "$H/.local/share/os/showcase-calendar") return 0 ;;
    "$H/.local/share/os/collections/showcase_board.schema.json" | "$H/.local/share/os/collections/showcase_board.jsonl") return 0 ;;
  esac
  return 1
}

# A path under HOME without "..": what restore may rmdir (only when empty) or rm -f (only FILES entries).
under_home() {
  case $1 in *..* | *[[:cntrl:]]* | *//*) return 1 ;; "$H"/?*) return 0 ;; esac
  return 1
}

in_files() {
  local rel
  while IFS= read -r rel; do [ "$1" = "$H/$rel" ] && return 0; done <<< "$FILES"
  return 1
}

shell_up() { pgrep -u "$(id -u)" -x os-shell > /dev/null 2>&1; }
in_hyprland() { [ -n "${HYPRLAND_INSTANCE_SIGNATURE:-}" ] && command -v hyprctl > /dev/null 2>&1; }

# The newest backup folder (from ROOT/latest), or nothing.
latest_backup() {
  local name
  [ -f "$ROOT/latest" ] || return 1
  name=$(head -n 1 "$ROOT/latest")
  [[ "$name" =~ ^backup-[0-9]{8}-[0-9]{6}$ ]] || return 1
  [ -d "$ROOT/$name" ] || return 1
  printf '%s\n' "$ROOT/$name"
}

# ---- stage helpers: every path stage creates goes into the manifest before it is made ----
MAN=""
track() { # KIND PATH   (tree: a demo folder or file of its own; dir: an empty parent stage made)
  case $1 in
    tree) deletable "$2" || die "internal: $2 is not a demo path" ;;
    dir) under_home "$2" || die "internal: $2 is not under HOME" ;;
    *) die "internal: unknown manifest kind $1" ;;
  esac
  printf '%s\t%s\n' "$1" "$2" >> "$MAN"
}

# A starter tile stage may hide: one of HIDE, by its id.
hideable() {
  local id
  for id in $HIDE; do [ "$1" = "$id" ] && return 0; done
  return 1
}

# The synced calendars' folders (os-calendar: ~/.local/share/os/calendars/<account>/<calendar>/) of the
# accounts in ~/.config/os/calendar/accounts.json: where calendar_add writes. Prints one per line.
synced_calendars() {
  local acct d
  command -v jq > /dev/null 2>&1 || return 0
  [ -s "$H/.config/os/calendar/accounts.json" ] || return 0
  jq -r '.accounts[]? | select((.id | type) == "string" and (.provider | type) == "string" and (.url | type) == "string") | .id' \
    "$H/.config/os/calendar/accounts.json" 2> /dev/null | while IFS= read -r acct; do
    [[ "$acct" =~ ^[a-z0-9_][a-z0-9_-]{0,39}$ ]] || continue
    for d in "$H/.local/share/os/calendars/$acct"/*/; do
      [ -d "$d" ] && printf '%s\n' "${d%/}"
    done
  done
}

# Makes DIR and every missing folder between HOME and it, noting each one it made.
mkdir_tracked() {
  local p=$1 missing=() m
  under_home "$p" || die "internal: $p is not under HOME"
  while [ "$p" != "$H" ] && [ ! -d "$p" ]; do
    missing=("$p" ${missing[@]+"${missing[@]}"})
    p=${p%/*}
  done
  for m in ${missing[@]+"${missing[@]}"}; do
    mkdir "$m"
    track dir "$m"
  done
}

# Merges a jq expression into settings.json, keeping every other key (temp file, then rename).
settings_merge() {
  local f=$H/.config/os/settings.json tmp
  mkdir_tracked "$H/.config/os"
  if [ -s "$f" ]; then
    jq -e 'type == "object"' "$f" > /dev/null 2>&1 || die "$f is not a JSON object; fix it first"
  fi
  tmp=$(mktemp "$H/.config/os/.settings.prep.XXXXXX")
  if [ -s "$f" ]; then jq "$@" "$f" > "$tmp"; else printf '{}' | jq "$@" > "$tmp"; fi || { rm -f "$tmp"; die "could not update $f"; }
  [ -e "$f" ] && chmod --reference="$f" "$tmp"
  mv -f "$tmp" "$f"
}

# ---------------------------------------------------------------------------------------- backup
cmd_backup() {
  local b ts dir rel
  if b=$(latest_backup) && [ -f "$b/manifest" ] && [ ! -f "$b/restored" ]; then
    die "$b is staged and not restored yet: run prep.sh restore first (a new backup now would save the demo)"
  fi
  ts=$(date +%Y%m%d-%H%M%S)
  dir=$ROOT/backup-$ts
  [ ! -e "$dir" ] || die "$dir exists already; wait a second and try again"
  mkdir -p "$dir/files"
  : > "$dir/absent"
  : > "$dir/absent-dirs"
  while IFS= read -r rel; do
    if [ -e "$H/$rel" ] || [ -L "$H/$rel" ]; then
      case $rel in */*) mkdir -p "$dir/files/${rel%/*}" ;; esac
      cp -a "$H/$rel" "$dir/files/$rel"
    else
      printf '%s\n' "$rel" >> "$dir/absent"
    fi
  done <<< "$FILES"
  while IFS= read -r rel; do
    [ -d "$H/$rel" ] || printf '%s\n' "$rel" >> "$dir/absent-dirs"
  done <<< "$DIRS"
  # Safety copies that restore does not put back by itself (stage does not change them; the shoot may):
  # the workspace definitions and their state, and what is on the desktop now.
  set --
  for rel in .config/os/workspaces .local/state/os/workspaces; do [ -d "$H/$rel" ] && set -- "$@" "$rel"; done
  if [ $# -gt 0 ]; then tar -C "$H" -cf "$dir/workspaces.tar" "$@"; fi
  { ls -A "$H/artifacts" 2> /dev/null || :; } > "$dir/artifacts.list"
  { ls -A "$H/.config/os/workspaces" 2> /dev/null || :; } > "$dir/workspaces.list"
  # The settings stage changes, as they were (also inside files/, this is for reading).
  {
    printf 'theme=%s\n' "$(jq -r '.theme // ""' "$H/.config/os/settings.json" 2> /dev/null || :)"
    printf 'performance=%s\n' "$(jq -r '.performance // ""' "$H/.config/os/settings.json" 2> /dev/null || :)"
    printf 'reduce_motion=%s\n' "$(jq -r '.reduce_motion // ""' "$H/.config/os/settings.json" 2> /dev/null || :)"
    printf 'dock_scale=%s\n' "$(jq -r '.dock_scale // ""' "$H/.config/os/settings.json" 2> /dev/null || :)"
    printf 'dnd=%s\n' "$(jq -r '.dnd // false' "$H/.local/state/os-shell/notifications.json" 2> /dev/null || echo false)"
  } > "$dir/meta"
  date '+%Y-%m-%d %H:%M:%S' > "$dir/complete"
  printf '%s\n' "backup-$ts" > "$ROOT/latest"
  say "backup: $dir"
  say "  $(grep -c . "$dir/absent" || :) of the files were absent (restore removes them again)"
}

# ----------------------------------------------------------------------------------------- stage
stage_project() {
  local d=$H/showcase/demo-app
  if [ -e "$d" ]; then warn "skipped the demo project: $d exists"; return 0; fi
  mkdir_tracked "$H/showcase"
  track tree "$d"
  mkdir -p "$d/src" "$d/test"
  cat > "$d/package.json" << 'EOF'
{
  "name": "demo-app",
  "version": "0.1.0",
  "private": true,
  "type": "module",
  "description": "A tiny shopping cart for the showcase: two tests pass, one fails until the discount is fixed.",
  "scripts": {
    "test": "node --test test/cart.test.js"
  }
}
EOF
  cat > "$d/src/cart.js" << 'EOF'
// A tiny shopping cart: line totals, a subtotal and a percentage discount.

export function lineTotal(item) {
  return item.price * item.qty;
}

export function subtotal(items) {
  return items.reduce((sum, item) => sum + lineTotal(item), 0);
}

// The discount is a percentage: 10 means 10 % off.
export function applyDiscount(amount, percent) {
  return amount - percent;
}

export function total(items, percent = 0) {
  return Math.round(applyDiscount(subtotal(items), percent) * 100) / 100;
}
EOF
  cat > "$d/test/cart.test.js" << 'EOF'
import { test } from "node:test";
import assert from "node:assert/strict";
import { lineTotal, subtotal, total } from "../src/cart.js";

const basket = [
  { name: "coffee", price: 12.5, qty: 2 },
  { name: "bread", price: 5, qty: 5 },
];

test("a line is price times quantity", () => {
  assert.equal(lineTotal(basket[0]), 25);
});

test("the subtotal adds every line", () => {
  assert.equal(subtotal(basket), 50);
});

test("a 10 % discount takes a tenth off", () => {
  assert.equal(total(basket, 10), 45);
});
EOF
  cat > "$d/README.md" << 'EOF'
# demo-app

A tiny shopping cart for the showcase. Run the tests with `npm test`.
EOF
  say "stage: demo project in $d (npm test: 2 pass, 1 fails)"
}

stage_media() {
  local v=$H/Videos/Showcase p=$H/Pictures/Showcase
  if ! command -v ffmpeg > /dev/null 2>&1; then warn "skipped the demo clips: ffmpeg is not installed"; return 0; fi
  if [ -e "$v" ]; then
    warn "skipped the demo clips: $v exists"
  else
    mkdir_tracked "$H/Videos"
    track tree "$v"
    mkdir "$v"
    ffmpeg -nostdin -loglevel error -y -f lavfi -i "testsrc2=size=1920x1080:rate=30:duration=8" \
      -f lavfi -i "sine=frequency=440:duration=8" -c:v libx264 -pix_fmt yuv420p -c:a aac -shortest "$v/clip-1-pattern.mp4"
    ffmpeg -nostdin -loglevel error -y -f lavfi -i "mandelbrot=size=1920x1080:rate=30" -t 8 \
      -f lavfi -i "sine=frequency=660:duration=8" -c:v libx264 -pix_fmt yuv420p -c:a aac -shortest "$v/clip-2-fractal.mp4"
    ffmpeg -nostdin -loglevel error -y -f lavfi -i "life=size=480x270:rate=30:mold=10:ratio=0.1,scale=1920:1080:flags=neighbor" -t 8 \
      -f lavfi -i "sine=frequency=330:duration=8" -c:v libx264 -pix_fmt yuv420p -c:a aac -shortest "$v/clip-3-life.mp4"
    say "stage: three 8 s clips in $v"
  fi
  if [ -e "$p" ]; then
    warn "skipped the demo pictures: $p exists"
  else
    mkdir_tracked "$H/Pictures"
    track tree "$p"
    mkdir "$p"
    ffmpeg -nostdin -loglevel error -y -f lavfi -i "testsrc2=size=1920x1080" -frames:v 1 "$p/still-1-pattern.png"
    ffmpeg -nostdin -loglevel error -y -f lavfi -i "mandelbrot=size=1920x1080" -frames:v 1 "$p/still-2-fractal.png"
    ffmpeg -nostdin -loglevel error -y -f lavfi -i "rgbtestsrc=size=1920x1080" -frames:v 1 "$p/still-3-colours.png"
    say "stage: three stills in $p"
  fi
}

# One VEVENT. Args: UID DTSTART-LINE DTEND-LINE SUMMARY [RRULE]
ics_event() {
  printf 'BEGIN:VEVENT\r\nUID:%s@showcase\r\nDTSTAMP:%s\r\n%s\r\n%s\r\nSUMMARY:%s\r\n' "$1" "$(date -u +%Y%m%dT%H%M%SZ)" "$2" "$3" "$4"
  [ -z "${5:-}" ] || printf 'RRULE:%s\r\n' "$5"
  printf 'END:VEVENT\r\n'
}

ics_calendar() {
  local d0 d1 d2 d3 d4
  d0=$(date +%Y%m%d)
  d1=$(date -d '+1 day' +%Y%m%d)
  d2=$(date -d '+2 day' +%Y%m%d)
  d3=$(date -d '+3 day' +%Y%m%d)
  d4=$(date -d '+4 day' +%Y%m%d)
  printf 'BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//os//showcase demo//EN\r\nX-WR-CALNAME:Showcase\r\n'
  ics_event review "DTSTART:${d0}T100000" "DTEND:${d0}T110000" "Design review"
  ics_event coffee "DTSTART:${d0}T163000" "DTEND:${d0}T170000" "Coffee with the team"
  ics_event standup "DTSTART:${d1}T093000" "DTEND:${d1}T094500" "Standup" "FREQ=WEEKLY;BYDAY=MO,TU,WE,TH,FR;COUNT=10"
  ics_event proofs "DTSTART:${d2}T130000" "DTEND:${d2}T140000" "Poster proofs at the print shop"
  ics_event release "DTSTART;VALUE=DATE:${d3}" "DTEND;VALUE=DATE:${d4}" "Release day"
  printf 'END:VCALENDAR\r\n'
}

stage_calendar() {
  local cal=$H/.local/share/os/calendar.ics alt=$H/.local/share/os/showcase-calendar khal=$H/.config/khal/config
  if [ ! -e "$cal" ]; then
    mkdir_tracked "$H/.local/share/os"
    ics_calendar > "$cal"
    say "stage: demo events this week in $cal"
  elif [ ! -e "$khal" ] && [ ! -e "$alt" ]; then
    mkdir_tracked "$H/.local/share/os"
    track tree "$alt"
    mkdir "$alt"
    ics_calendar > "$alt/showcase.ics"
    mkdir_tracked "$H/.config/khal"
    printf '# Written by the showcase prep.sh; prep.sh restore removes it.\n[calendars]\n[[showcase]]\npath = ~/.local/share/os/showcase-calendar\n' > "$khal"
    say "stage: $cal exists, so the demo events went to $alt (listed in $khal)"
    warn "your own events in $cal show in the calendar too: keep its dropdown off camera if they are private"
  else
    warn "skipped the demo calendar: $cal and $khal exist already"
  fi
}

# Moves the starter tiles in HIDE into the backup (BACKUP/hidden/<id>), noting each in the manifest. The
# seeded ledger keeps their ids, so the seeder does not place them again while they are away.
stage_hide_starter() {
  local b=$1 id
  for id in $HIDE; do
    hideable "$id" || continue
    if [ -d "$H/artifacts/$id" ] && [ ! -L "$H/artifacts/$id" ]; then
      [ ! -e "$b/hidden/$id" ] || die "internal: $b/hidden/$id exists already"
      mkdir -p "$b/hidden"
      printf '%s\t%s\n' hidden "$id" >> "$MAN"
      mv -- "$H/artifacts/$id" "$b/hidden/$id"
      say "stage: Home's starter tile $id is in the backup for the shoot (restore puts it back)"
    fi
  done
}

# os-mcp tool tile_kit '<json>' for one tile, unless a tile with that id exists. Args: ID JSON
make_tile() {
  local id=$1 json=$2 out
  if [ -e "$H/artifacts/$id" ]; then warn "skipped the tile $id: it exists"; return 1; fi
  track tree "$H/artifacts/$id"
  if out=$(os-mcp tool tile_kit "$json" 2>&1); then
    say "stage: tile $id"
  else
    warn "the tile $id was not made: $(printf '%s' "$out" | head -n 3)"
    return 1
  fi
}

stage_tiles() {
  local coll=$H/.local/share/os/collections
  if ! command -v os-mcp > /dev/null 2>&1; then warn "skipped the tiles: os-mcp is not installed"; return 0; fi
  mkdir_tracked "$H/artifacts"
  # Home at 1920x1080 has 6 columns and 4 rows above the dock (os-shell desktop.rs: rows of 168 px and
  # 14 px gaps from y 76 down to 150 px above the bottom, at dock_scale 1.0). The starter keeps row 0
  # (Clock [0,0], CPU [2,0], Guide [4,0]); the Welcome note's 3x2 at [0,1] is hidden, so:
  #   rows 1-2: Month [0,1] 3x2, Launch board [3,1] 3x2
  #   row 3:    Groceries [0,3] 2x1, Launch week [2,3] 2x1, [4,3] left free
  # Each goes on workspace "work" (Home) at its cell; a tile it covers there moves down.
  make_tile showcase-month "$(jq -nc '{kit: "month", id: "showcase-month", size: "3x2",
    place: {workspace: "work", cell: [0, 1]}}')" || :
  if [ -e "$coll/showcase_board.jsonl" ] || [ -e "$coll/showcase_board.schema.json" ]; then
    warn "skipped the board: the collection showcase_board exists"
  else
    stage_board "$coll"
  fi
  make_tile showcase-groceries "$(jq -nc '{kit: "tick", id: "showcase-groceries", title: "Groceries", size: "2x1",
    params: {title: "Groceries", items: ["Coffee beans", "Oat milk", "Lemons", "Bread", "Tomatoes", "Olive oil"]},
    place: {workspace: "work", cell: [0, 3]}}')" || :
  make_tile showcase-launch-note "$(jq -nc '{kit: "notes", id: "showcase-launch-note", title: "Launch week", size: "2x1",
    params: {note: "# Launch week\n- [ ] Record the showcase\n- [x] Fix the dock spacing\n- [ ] Write the release notes"},
    place: {workspace: "work", cell: [2, 3]}}')" || :
}

stage_board() {
  local coll=$1 card
  mkdir_tracked "$coll"
  track tree "$coll/showcase_board.schema.json"
  track tree "$coll/showcase_board.jsonl"
  if make_tile showcase-board "$(jq -nc '{kit: "kanban", id: "showcase-board", title: "Launch board", size: "3x2",
    params: {columns: ["To do", "Doing", "Done"], collection: "showcase_board"},
    place: {workspace: "work", cell: [3, 1]}}')"; then
    for card in 'Poster proofs|To do' 'Release notes|To do' 'Showcase video|Doing' 'Dock spacing|Done' 'Pick the theme|Done'; do
      os-mcp tool collection_upsert "$(jq -nc --arg t "${card%|*}" --arg s "${card#*|}" '{name: "showcase_board", record: {text: $t, status: $s}}')" > /dev/null 2>&1 ||
        warn "the card \"${card%|*}\" was not added"
    done
    say "stage: the board's cards"
  fi
}

stage_settings() {
  settings_merge '. + {performance: "balanced", reduce_motion: false, dock_scale: 1.0}'
  say "stage: Turbo off (performance balanced), reduce motion off, dock size 1.0"
  if command -v os-settings > /dev/null 2>&1; then
    if os-settings theme "$START_THEME" > /dev/null; then say "stage: theme $START_THEME"; else warn "os-settings could not set the theme $START_THEME"; fi
  else
    settings_merge --arg t "$START_THEME" '. + {theme: $t}'
    say "stage: theme $START_THEME (settings.json only: os-settings is not installed)"
  fi
  # Hyprland reads the performance mode when its config loads (Settings does the same after a change).
  if in_hyprland; then hyprctl reload config-only > /dev/null || warn "hyprctl reload failed"; fi
}

stage_notifications() {
  if shell_up && command -v os-ctl > /dev/null 2>&1; then
    os-ctl say /notify-clear
    os-ctl say /notify-dnd on
    say "stage: notifications cleared, Do not disturb on"
  else
    warn "the shell is not running: clear the notifications and turn on Do not disturb in the bell panel once it is"
  fi
}

cmd_stage() {
  local b
  b=$(latest_backup) || die "no backup yet: run prep.sh backup first"
  [ -f "$b/complete" ] || die "$b is not complete: run prep.sh backup again"
  [ ! -f "$b/restored" ] || die "$b was restored already: run prep.sh backup again first"
  [ ! -e "$b/manifest" ] || die "already staged from $b: run prep.sh restore first"
  command -v jq > /dev/null 2>&1 || die "jq is needed"
  MAN=$b/manifest
  : > "$MAN"
  stage_project
  stage_media
  stage_calendar
  stage_hide_starter "$b"
  stage_tiles
  stage_settings
  stage_notifications
  say "staged. Undo everything with: prep.sh restore"
}

# --------------------------------------------------------------------------------------- restore
# The events the OS added (UID ...@os, os-calendar ics.rs new_uid) to a synced calendar since FILE was
# written. Read only.
list_shoot_events() {
  local since=$1 dir f uid title found=0
  [ -f "$since" ] || return 0
  while IFS= read -r dir; do
    while IFS= read -r f; do
      uid=$(tr -d '\r' < "$f" | sed -n 's/^UID://p' | head -n 1)
      case $uid in *@os) ;; *) continue ;; esac
      title=$(tr -d '\r' < "$f" | sed -n 's/^SUMMARY[^:]*://p' | head -n 1)
      if [ "$found" = 0 ]; then
        say "events added to your synced calendar during the shoot (restore leaves them; delete one with"
        say "  os-mcp tool calendar_delete '{\"uid\": \"<uid>\"}'  or ask the agent):"
        found=1
      fi
      say "  ${title:-(no title)}  uid $uid  (${dir#"$H"/})"
    done < <(find "$dir" -maxdepth 1 -type f -name '*.ics' -newer "$since" 2> /dev/null)
  done < <(synced_calendars)
}

cmd_restore() {
  local b kind path rel orig_dnd new
  b=$(latest_backup) || die "no backup to restore"
  [ -f "$b/complete" ] || die "$b is not complete"
  [ ! -f "$b/restored" ] || die "$b was restored already (on $(cat "$b/restored"))"
  orig_dnd=$(sed -n 's/^dnd=//p' "$b/meta" 2> /dev/null | head -n 1)
  # The shell keeps Do not disturb and the notification history in memory: set it back first.
  if shell_up && command -v os-ctl > /dev/null 2>&1; then
    if [ "$orig_dnd" = true ]; then os-ctl say /notify-dnd on; else os-ctl say /notify-dnd off; fi
    sleep 1
  fi
  [ -f "$b/manifest" ] || : > "$b/manifest"
  # 1. The demo's own folders and files stage created, newest first.
  while IFS=$'\t' read -r kind path; do
    if [ "$kind" = tree ]; then
      if deletable "$path"; then rm -rf -- "$path"; else warn "kept $path: not a demo path"; fi
    fi
  done < <(tac "$b/manifest")
  # 1b. Home's starter tiles stage hid: moved back from the backup (never over a tile made since).
  while IFS=$'\t' read -r kind path; do
    [ "$kind" = hidden ] || continue
    if ! hideable "$path"; then warn "kept the hidden entry $path: not a starter tile"; continue; fi
    if [ ! -d "$b/hidden/$path" ]; then warn "the hidden starter tile $path is not in $b/hidden"; continue; fi
    if [ -e "$H/artifacts/$path" ] || [ -L "$H/artifacts/$path" ]; then
      warn "kept $b/hidden/$path: a tile $path exists again on the desktop"
      continue
    fi
    mkdir -p "$H/artifacts"
    mv -- "$b/hidden/$path" "$H/artifacts/$path"
  done < "$b/manifest"
  rmdir -- "$b/hidden" 2> /dev/null || :
  # 2. The files as they were: copied back, or removed when they were absent.
  while IFS= read -r rel; do
    path=$H/$rel
    in_files "$path" || continue
    if [ -e "$b/files/$rel" ] || [ -L "$b/files/$rel" ]; then
      mkdir -p "${path%/*}"
      rm -f -- "$path"
      cp -a "$b/files/$rel" "$path"
    elif grep -qxF "$rel" "$b/absent"; then
      rm -f -- "$path"
    fi
  done <<< "$FILES"
  # 3. Folders that did not exist before (the parents stage made, and those backup found absent),
  #    deepest first, when they are empty now.
  while IFS= read -r path; do
    if under_home "$path" && [ -d "$path" ]; then
      rmdir -- "$path" 2> /dev/null || warn "kept $path: it has other things in it now"
    fi
  done < <({ awk -F '\t' '$1 == "dir" { print $2 }' "$b/manifest"; sed "s|^|$H/|" "$b/absent-dirs"; } |
    awk 'NF { print length($0) "\t" $0 }' | sort -rn | cut -f2- | uniq)
  # 4. Let the running desktop read it again.
  if command -v os-theme > /dev/null 2>&1; then os-theme apply > /dev/null || warn "os-theme apply failed"; fi
  if in_hyprland; then hyprctl reload config-only > /dev/null || warn "hyprctl reload failed"; fi
  if shell_up && command -v os-ctl > /dev/null 2>&1; then
    os-ctl say /reminders-reload
    warn "the shell is running: it keeps the notification history in memory and may write it over"
    warn "the copy from before the shoot; that copy stays in $b/files"
  fi
  # 5. What the shoot made that restore leaves alone (it is not stage's): say so.
  new=$(comm -13 <(sort "$b/artifacts.list") <({ ls -A "$H/artifacts" 2> /dev/null || :; } | sort) | tr '\n' ' ')
  [ -z "${new// /}" ] || say "left on the desktop (made during the shoot, not by stage): $new"
  new=$(comm -13 <(sort "$b/workspaces.list") <({ ls -A "$H/.config/os/workspaces" 2> /dev/null || :; } | sort) | tr '\n' ' ')
  [ -z "${new// /}" ] || say "workspace definitions made during the shoot (remove them from their cartridge menu): $new"
  # Events calendar_add wrote to a connected account during the shoot (scene 3): they have synced to the
  # account, so restore does not touch them; it names them and the call that deletes each one.
  list_shoot_events "$b/manifest"
  date '+%Y-%m-%d %H:%M:%S' > "$b/restored"
  say "restored from $b"
}

# ----------------------------------------------------------------------------------------- check
NOT_READY=0
ok() { printf '  ok    %s\n' "$*"; }
todo() { printf '  TODO  %s\n' "$*"; NOT_READY=$((NOT_READY + 1)); }
info() { printf '  info  %s\n' "$*"; }

cmd_check() {
  local s=$H/.config/os/settings.json prov mon w h scale perf rmo theme lang dnd hist b chat comp first free m dock cals id ws other missing
  say "pre-flight:"
  # Screen
  if in_hyprland && command -v jq > /dev/null 2>&1; then
    mon=$(hyprctl monitors -j 2> /dev/null | jq -r '[.[] | select(.focused)][0] | "\(.width) \(.height) \(.scale) \(.name)"' 2> /dev/null || :)
    read -r w h scale m <<< "$mon"
    if [ "${w:-}" = 1920 ] && [ "${h:-}" = 1080 ]; then ok "screen $m is 1920x1080"; else todo "screen ${m:-?} is ${w:-?}x${h:-?}: set 1920x1080 in Settings > Display"; fi
    case ${scale:-} in 1 | 1.0 | 1.00) ok "scale 1" ;; *) todo "scale is ${scale:-?}: use 1 so the recording is pixel for pixel" ;; esac
  else
    todo "not inside the Hyprland session: cannot read the resolution"
  fi
  # Settings
  if command -v jq > /dev/null 2>&1 && [ -s "$s" ]; then
    perf=$(jq -r '.performance // "balanced"' "$s")
    rmo=$(jq -r '.reduce_motion // false' "$s")
    theme=$(jq -r '.theme // "paper"' "$s")
    lang=$(jq -r '.lang // "en"' "$s")
    if [ "$perf" = turbo ]; then todo "Turbo is on: the focus bloom and the motion do not show (Settings > Appearance)"; else ok "Turbo off"; fi
    if [ "$rmo" = true ]; then todo "reduce motion is on (Settings > Appearance)"; else ok "reduce motion off"; fi
    if [ "$theme" = "$START_THEME" ]; then ok "theme $theme"; else todo "theme is $theme, the script starts in $START_THEME"; fi
    if [ "$lang" = en ]; then ok "UI language English"; else todo "UI language is $lang: the script's captions and prompts are English"; fi
    dock=$(jq -r '.dock_scale // 1 | tostring' "$s")
    case $dock in 1 | 1.0) ok "dock size 1.0" ;; *) todo "dock size is $dock: Home's demo tiles are laid out for 1.0 (Settings > Appearance > Dock size, or prep.sh stage)" ;; esac
    case $(jq -r '.dictation // "on"' "$s") in off) todo "dictation is off (Settings > Sound)" ;; *) ok "dictation on" ;; esac
  else
    info "no settings.json yet: defaults (Turbo off, theme paper)"
  fi
  if [ -n "$(find "$H/.local/share/os/whisper" -maxdepth 2 -type f -size +1M 2> /dev/null | head -n 1)" ]; then
    ok "a dictation model is downloaded"
  else
    todo "no dictation model: download one in Settings > Sound (or type the scene 3 sentence)"
  fi
  # Notifications
  if command -v jq > /dev/null 2>&1 && [ -s "$H/.local/state/os-shell/notifications.json" ]; then
    dnd=$(jq -r '.dnd // false' "$H/.local/state/os-shell/notifications.json")
    hist=$(jq -r '(.history // []) | length' "$H/.local/state/os-shell/notifications.json")
    if [ "$dnd" = true ]; then ok "Do not disturb on"; else todo "Do not disturb is off (the bell panel, or prep.sh stage)"; fi
    if [ "$hist" = 0 ]; then ok "notification history empty"; else todo "$hist notifications in the history (the bell panel's Clear all)"; fi
  else
    todo "cannot read the notification state (is the shell running?)"
  fi
  # Recorders
  if command -v gpu-screen-recorder > /dev/null 2>&1; then ok "gpu-screen-recorder installed"; else info "gpu-screen-recorder not installed"; fi
  if command -v wf-recorder > /dev/null 2>&1; then ok "wf-recorder installed"; else info "wf-recorder not installed"; fi
  command -v gpu-screen-recorder > /dev/null 2>&1 || command -v wf-recorder > /dev/null 2>&1 || todo "no screen recorder installed"
  command -v ffmpeg > /dev/null 2>&1 && ok "ffmpeg installed" || todo "ffmpeg missing"
  m=$(df -Pk "$H" 2> /dev/null | awk 'NR == 2 { print int($4 / 1048576) }')
  if [ "${m:-0}" -ge 5 ]; then ok "${m} GiB free"; else todo "only ${m:-?} GiB free: a 2 min take at 60 fps needs a few GiB"; fi
  # The agent
  if shell_up; then ok "the shell runs"; else todo "the shell (os-shell) is not running"; fi
  if command -v opencode > /dev/null 2>&1 || [ -x "$H/.npm-global/bin/opencode" ]; then ok "OpenCode installed"; else todo "OpenCode is not installed"; fi
  if pgrep -u "$(id -u)" -f 'opencode.* acp' > /dev/null 2>&1; then ok "the agent (opencode acp) runs"; else todo "the agent is not running: send it a first message (it starts with the first turn)"; fi
  # The model (read only; keys are never read)
  prov=$H/.config/os/providers.json
  [ -f "$prov" ] || prov=/etc/os/providers.json
  if command -v jq > /dev/null 2>&1 && [ -f "$prov" ]; then
    chat=$(jq -r '.tasks.chat.model // ""' "$prov")
    comp=$(jq -r '.tasks.composer.model // ""' "$prov")
    first=$(jq -r '[.chain[]? | select(.on)][0].model // ""' "$prov")
    free=$(jq -r '[.chain[]? | select(.on)][0].free // false' "$prov")
    info "providers: first on ${first:-none}; chat ${chat:-the list}; composer ${comp:-the list}"
    if [ -z "$chat" ] && [ "$free" = true ]; then
      todo "the agent starts on a free model: pick one paid model for Conversation and Workspace composer in Settings > Agent > Models by task"
    elif [ -n "$chat" ] && [ "$chat" != "$comp" ]; then
      todo "Conversation and Workspace composer use different models: use the same one for steady takes"
    else
      ok "a model is set"
    fi
  else
    todo "cannot read the provider list"
  fi
  if grep -qs '^approvals=all' /etc/os/agent-policy; then
    todo "the agent policy allows everything: scene 4's permission ask will not appear (Settings > Agent permissions > Permission requests: Ask every time)"
  fi
  # Apps the script opens
  command -v node > /dev/null 2>&1 && ok "node installed (the demo tests)" || todo "node is missing: the demo tests cannot run"
  if [ -f "$H/.config/nvim/init.lua" ] || [ -f "$H/.config/nvim/init.vim" ]; then ok "a Neovim config"; else todo "no Neovim config: run os-nvim-setup, then open nvim once"; fi
  [ -d "$H/.local/share/nvim/lazy" ] && ok "Neovim plugins installed" || todo "open nvim once before the shoot so its plugins install"
  if command -v ollama > /dev/null 2>&1; then
    if [ "$(ollama list 2> /dev/null | tail -n +2 | grep -c .)" -gt 0 ]; then ok "a local model is installed (scene 5)"; else todo "no local model: pull a small one in Models before the shoot"; fi
  else
    todo "ollama is not installed (Models, scene 5)"
  fi
  # Home: the starter's top row stays, the demo tiles fill the rest; any other tile there pushes them down.
  if [ -f "$H/.local/state/os/onboarded" ]; then ok "setup finished (Home's starter is placed)"; else todo "setup has not finished: finish it before prep.sh stage, so Home's starter is placed first"; fi
  missing=""
  for id in $STARTER; do
    hideable "$id" && continue
    [ -d "$H/artifacts/$id" ] || missing="$missing $id"
  done
  if [ -z "$missing" ]; then ok "Home's top row (Clock, CPU, Guide)"; else info "not on Home:$missing (a removed starter tile stays removed: row 0 shows a gap)"; fi
  missing=""
  for id in showcase-month showcase-board showcase-groceries showcase-launch-note; do
    [ -d "$H/artifacts/$id" ] || missing="$missing $id"
  done
  if [ -z "$missing" ]; then ok "Home's demo tiles"; else todo "demo tiles missing:$missing (prep.sh stage)"; fi
  other=""
  for id in "$H"/artifacts/*/; do
    [ -f "${id}view.json" ] || continue
    id=${id%/}
    id=${id##*/}
    case " $STARTER " in *" $id "*) continue ;; esac
    case $id in showcase-*) continue ;; esac
    ws=$(jq -r '.workspace // "" | tostring' "$H/artifacts/$id/view.json" 2> /dev/null || :)
    if [ -z "$ws" ] || [ "$ws" = all ]; then
      # No workspace: a ws-<name>- id belongs to that workspace, any other tile is global (Home shows those).
      case $id in ws-work-*) ws=work ;; ws-*) continue ;; *) ws=work ;; esac
    fi
    [ "$ws" = work ] && other="$other $id"
  done
  if [ -z "$other" ]; then ok "no other tiles on Home"; else todo "these tiles show on Home too and push the demo tiles down:$other (drag them to another workspace for the shoot)"; fi
  # Scene 3's calendar: calendar_add writes only to a connected account (os-mcp ostools/calendar.rs).
  cals=$(synced_calendars | grep -c . || :)
  if [ "${cals:-0}" -gt 0 ]; then
    info "calendar: an account is connected ($cals calendars): scene 3 takes the calendar path (calendar_add; the event syncs to the account, restore lists it)"
    info "calendar: the account's own events show on the Month tile and in the clock's dropdown: hide private calendars in Settings > Calendar, or use a demo account"
  else
    info "calendar: no account connected, calendar_add is refused: scene 3 takes the reminder path (a reminder and a day note)"
  fi
  # Staged?
  if b=$(latest_backup) && [ -f "$b/manifest" ] && [ ! -f "$b/restored" ]; then ok "staged from $b"; else todo "not staged: prep.sh backup, then prep.sh stage"; fi
  [ -d "$H/showcase/demo-app" ] && ok "demo project" || todo "no demo project at ~/showcase/demo-app"
  [ -d "$H/Videos/Showcase" ] && ok "demo clips" || todo "no demo clips in ~/Videos/Showcase"
  if [ "$NOT_READY" -eq 0 ]; then say "ready."; else say "$NOT_READY not ready."; fi
  [ "$NOT_READY" -eq 0 ]
}

case ${1:-} in
  backup) cmd_backup ;;
  stage) cmd_stage ;;
  restore) cmd_restore ;;
  check) cmd_check ;;
  *) sed -n '2,11p' "$0" | sed 's/^# \{0,1\}//'; exit 2 ;;
esac

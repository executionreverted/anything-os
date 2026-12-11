#!/bin/bash
# Tests for os-theme render btop / firefox / nvim (contrast of the scheme included) and the policies stylesheet pref. Run: bash image/test-os-theme.sh
set -u
HERE=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
BIN=$HERE/rootfs/usr/bin/os-theme
export OS_THEME_DEFAULTS=$HERE/rootfs/etc/os/theme/theme.toml
# Act as if Firefox were installed (the first-run profile is only pre-created where it is).
export OS_THEME_FIREFOX=1
# No colour theme resolver unless a case sets one: the shipped defaults are the palette.
# OS_THEME_TEST_RESOLVER=/path/to/os-settings runs the cases against the real resolver too.
export OS_THEME_RESOLVE=/nonexistent/os-settings
unset OS_THEME_PALETTE
FAILS=0
TMPS=()
trap 'rm -rf "${TMPS[@]}"' EXIT
# The image marker (/etc/os/image): absent by default, as on a package install, whatever the host has.
# image_on / image_off switch it for the cases that differ.
MARKS=$(mktemp -d); TMPS+=("$MARKS")
image_on()  { : > "$MARKS/image"; export OS_IMAGE_MARKER=$MARKS/image; }
image_off() { export OS_IMAGE_MARKER=$MARKS/none; }
image_off

ok()   { echo "PASS: $1"; }
bad()  { echo "FAIL: $1"; FAILS=$((FAILS + 1)); }
check() { # name command...
  local n=$1; shift
  if "$@" >/dev/null 2>&1; then ok "$n"; else bad "$n"; fi
}
fresh() { # new temp HOME with its own XDG_CONFIG_HOME
  T=$(mktemp -d); TMPS+=("$T")
  export HOME=$T/home XDG_CONFIG_HOME=$T/home/.config XDG_STATE_HOME=$T/home/.local/state
  mkdir -p "$HOME"
}
run() { bash "$BIN" render "$@"; }
val() { sed -n "s/^$1 *= *\"\(.*\)\"$/\1/p" "$OS_THEME_DEFAULTS" | head -1; }

BEGIN_CSS='/* >>> os-theme:generated (do not edit inside this block; regenerated on theme change) */'
END_CSS='/* <<< os-theme:generated */'

bash -n "$BIN" && ok "bash -n" || bad "bash -n"

# ---- btop: fresh
fresh
out=$(run btop)
TH=$XDG_CONFIG_HOME/btop/themes/os.theme
check "btop: render prints changed=2" test "$out" = "changed=2"
check "btop: main_bg is the bg value" grep -qx "theme\[main_bg\]=\"$(val bg)\"" "$TH"
check "btop: main_fg is the text value" grep -qx "theme\[main_fg\]=\"$(val text)\"" "$TH"
check "btop: marker comment" grep -q 'os-theme:generated' "$TH"
missing=""
for k in main_bg main_fg title hi_fg selected_bg selected_fg inactive_fg graph_text meter_bg proc_misc \
         cpu_box mem_box net_box proc_box div_line; do
  grep -qE "^theme\[$k\]=\"#[0-9a-f]{6}\"$" "$TH" || missing+=" $k"
done
for g in temp cpu free cached available used download upload process; do
  for s in start mid end; do
    grep -qE "^theme\[${g}_$s\]=\"#[0-9a-f]{6}\"$" "$TH" || missing+=" ${g}_$s"
  done
done
[ -z "$missing" ] && ok "btop: every key present, quoted #rrggbb" || bad "btop: missing:$missing"
check "btop: hot end is accent" grep -qx "theme\[temp_end\]=\"$(val accent)\"" "$TH"
check "btop: btop.conf created" grep -qx 'color_theme = "os"' "$XDG_CONFIG_HOME/btop/btop.conf"
check "btop: theme_background False" grep -qx 'theme_background = False' "$XDG_CONFIG_HOME/btop/btop.conf"
check "btop: conf carries marker" grep -q 'os-theme:generated' "$XDG_CONFIG_HOME/btop/btop.conf"
check "btop: second run changed=0" test "$(run btop)" = "changed=0"

# ---- btop: existing conf with Default
fresh
mkdir -p "$XDG_CONFIG_HOME/btop"
printf '#? Config\nshown_boxes = "cpu mem"\ncolor_theme = "Default"\nupdate_ms = 2000\n' > "$XDG_CONFIG_HOME/btop/btop.conf"
run btop >/dev/null
check "btop: Default switched to os, other lines intact" \
  test "$(cat "$XDG_CONFIG_HOME/btop/btop.conf")" = "$(printf '#? Config\nshown_boxes = "cpu mem"\ncolor_theme = "os"\nupdate_ms = 2000')"
check "btop: existing conf rerun changed=0" test "$(run btop)" = "changed=0"

# ---- btop: user theme left alone
fresh
mkdir -p "$XDG_CONFIG_HOME/btop"
printf 'color_theme = "nord"\nupdate_ms = 2000\n' > "$XDG_CONFIG_HOME/btop/btop.conf"
cp "$XDG_CONFIG_HOME/btop/btop.conf" "$T/before"
run btop >/dev/null
check "btop: nord left alone" cmp -s "$T/before" "$XDG_CONFIG_HOME/btop/btop.conf"

# ---- nvim: fresh
lua_ok() { # file: syntax check with whatever Lua is here (or nvim); 0 ok, 1 bad, 3 no checker
  if command -v luac >/dev/null; then luac -p "$1"
  elif command -v luac5.4 >/dev/null; then luac5.4 -p "$1"
  elif command -v luajit >/dev/null; then luajit -bl "$1" >/dev/null
  elif command -v lua >/dev/null; then lua -e 'assert(loadfile(arg[1]))' "$1"
  elif command -v nvim >/dev/null; then nvim --clean --headless -l <(echo 'assert(loadfile(arg[1]))') "$1"
  else return 3; fi
}
lua_check() { # name file
  lua_ok "$2" >/dev/null 2>&1; local r=$?
  if [ $r = 0 ]; then ok "$1"; elif [ $r = 3 ]; then echo "SKIP: $1 (no luac/luajit/lua here)"; else bad "$1"; fi
}
fresh
out=$(run nvim)
NV=$XDG_CONFIG_HOME/nvim/colors/os.lua
check "nvim: render prints changed=2 (scheme and status line)" test "$out" = "changed=2"
check "nvim: marker on the first line" test "$(head -1 "$NV" | grep -c 'os-theme:generated')" = 1
check "nvim: dark/light flag set" grep -qx 'local light = true' "$NV"
for k in bg tile edge lit key text muted faint alert; do
  check "nvim: palette $k is #rrggbb" grep -qE "^  $k = \"#[0-9a-f]{6}\",$" "$NV"
done
check "nvim: bg is the bg value" grep -qx "  bg = \"$(val bg)\"," "$NV"
check "nvim: alert is the accent value" grep -qx "  alert = \"$(val accent)\"," "$NV"
for g in Normal Comment String Visual StatusLine @function TelescopeNormal LazyNormal SnacksPickerDir WhichKeyNormal BufferLineFill BlinkCmpMenu NeoTreeNormal DiagnosticError GitSignsAdd; do
  check "nvim: group $g" grep -qF "\"$g\"" "$NV"
done
check "nvim: lualine theme next to it" grep -q 'normal = mode("#' "$XDG_CONFIG_HOME/nvim/lua/lualine/themes/os.lua"
check "nvim: colors_name is os" grep -qF 'vim.g.colors_name = "os"' "$NV"
lua_check "nvim: valid Lua (light)" "$NV"
check "nvim: second run changed=0" test "$(run nvim)" = "changed=0"
# dark palette
mkdir -p "$XDG_CONFIG_HOME/os"
printf 'bg = "#191918"\ntile = "#222221"\ntext = "#ecebe6"\n' > "$XDG_CONFIG_HOME/os/theme.toml"
out=$(run nvim)
check "nvim: palette change rewrites both" test "$out" = "changed=2"
check "nvim: dark flag set" grep -qx 'local light = false' "$NV"
check "nvim: dark bg in file" grep -qx '  bg = "#191918",' "$NV"
lua_check "nvim: valid Lua (dark)" "$NV"
check "nvim: dark rerun changed=0" test "$(run nvim)" = "changed=0"
# the user's own files stay untouched
fresh
mkdir -p "$XDG_CONFIG_HOME/nvim/colors"
printf 'vim.opt.number = false -- mine\n' > "$XDG_CONFIG_HOME/nvim/init.lua"
printf 'set number\n' > "$XDG_CONFIG_HOME/nvim/init.vim"
printf '" my own os scheme\n' > "$XDG_CONFIG_HOME/nvim/colors/os.lua"
cp -r "$XDG_CONFIG_HOME/nvim" "$T/nvim.before"
out=$(run nvim 2>/dev/null)
check "nvim: user init.lua, init.vim and their own colors/os.lua untouched" diff -r "$T/nvim.before" "$XDG_CONFIG_HOME/nvim"
check "nvim: user-owned colors/os.lua reports changed=0" test "$out" = "changed=0"
rm "$XDG_CONFIG_HOME/nvim/colors/os.lua"; cp "$T/nvim.before/init.lua" "$T/init.lua.keep"
run nvim >/dev/null
check "nvim: init.lua byte for byte after a render" cmp -s "$T/init.lua.keep" "$XDG_CONFIG_HOME/nvim/init.lua"
check "nvim: init.vim byte for byte after a render" cmp -s "$T/nvim.before/init.vim" "$XDG_CONFIG_HOME/nvim/init.vim"
check "nvim: only colors/os.lua and its lualine theme were added" test "$(cd "$XDG_CONFIG_HOME/nvim" && find . -type f | sort | tr '\n' ' ')" = "./colors/os.lua ./init.lua ./init.vim ./lua/lualine/themes/os.lua "
# the shipped defaults
DEF=$HERE/rootfs/etc/xdg/nvim
lua_check "nvim: os-defaults.lua is valid Lua" "$DEF/os-defaults.lua"
check "nvim: defaults set clipboard, mouse, undofile" bash -c "grep -q 'clipboard = \"unnamedplus\"' '$DEF/os-defaults.lua' && grep -q 'mouse = \"a\"' '$DEF/os-defaults.lua' && grep -q 'undofile = true' '$DEF/os-defaults.lua'"
check "nvim: defaults pick our scheme only without a user config" bash -c "grep -q 'has_own' '$DEF/os-defaults.lua' && grep -q 'colorscheme, \"os\"' '$DEF/os-defaults.lua'"
check "nvim: sysinit.vim loads the defaults" grep -q 'luafile /etc/xdg/nvim/os-defaults.lua' "$DEF/sysinit.vim"

# ---- nvim: contrast (WCAG 2) of every pair the scheme defines, for each shipped theme
# hl(): text, 4.5:1. ui(): line numbers, borders, signs, 3:1. deco(): guides and whitespace marks, 1.5:1.
# A foreground alone is measured on the background, the current line and floats; a background alone carries
# Normal text. lualine: every mode block and section, 4.5:1.
CONTRAST_AWK='
function hexv(h, i) { return index("0123456789abcdef", substr(h, i, 1)) - 1 }
function chan(h, i,  v) { v = (hexv(h, i) * 16 + hexv(h, i + 1)) / 255; return v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ^ 2.4 }
function lum(h) { h = tolower(h); sub(/^#/, "", h); return 0.2126 * chan(h, 1) + 0.7152 * chan(h, 3) + 0.0722 * chan(h, 5) }
function ratio(a, b,  x, y) { x = lum(a); y = lum(b); return x > y ? (x + 0.05) / (y + 0.05) : (y + 0.05) / (x + 0.05) }
function check(cls, what, fg, bg,  r) {
  r = ratio(fg, bg); n[cls]++
  if (!(cls in lo) || r < lo[cls]) { lo[cls] = r; at[cls] = what }
  if (r < need[cls]) { printf "  low %s %s: %s on %s = %.2f (needs %.1f)\n", cls, what, fg, bg, r, need[cls]; bad++ }
}
BEGIN { need["hl"] = 4.5; need["ui"] = 3; need["deco"] = 1.5; need["lualine"] = 4.5 }
FNR == 1 { file++ }
file == 1 && /^  [a-z_0-9]+ = "#[0-9a-f]+",$/ { k = $1; v = $3; gsub(/[",]/, "", v); c[k] = v; next }
file == 1 && /^(hl|ui|deco)\("/ {
  cls = substr($0, 1, index($0, "(") - 1); g = $0; sub(/^[a-z]+\("/, "", g); sub(/".*/, "", g)
  fg = ""; bg = ""
  if (match($0, /fg = c\.[a-z_0-9]+/)) fg = c[substr($0, RSTART + 7, RLENGTH - 7)]
  if (match($0, /bg = (clear and "NONE" or )?c\.[a-z_0-9]+/)) { b = substr($0, RSTART, RLENGTH); sub(/.*c\./, "", b); bg = c[b] }
  if ($0 ~ /bg = base/) bg = c["bg"]
  if (fg != "" && bg != "") check(cls, g, fg, bg)
  else if (fg != "") { check(cls, g, fg, c["bg"]); check(cls, g " (current line)", fg, c["cur"]); check(cls, g " (float)", fg, c["pop"]) }
  else if (bg != "" && cls != "deco") check(cls, g " (Normal text)", c["text"], bg)
  next
}
file == 2 {
  line = $0
  while (match(line, /fg = "#[0-9a-f]+", bg = "#[0-9a-f]+"/)) {
    p = substr(line, RSTART, RLENGTH); line = substr(line, RSTART + RLENGTH)
    check("lualine", "section", substr(p, 7, 7), substr(p, 23, 7))
  }
  if (match($0, /mode\("#[0-9a-f]+", "#[0-9a-f]+"\)/)) { p = substr($0, RSTART, RLENGTH); m = $1; check("lualine", m " mode", substr(p, 18, 7), substr(p, 7, 7)) }
}
END {
  for (k in n) printf "  %-7s %3d pairs, lowest %.2f (%s)\n", k, n[k], lo[k], at[k]
  exit bad > 0
}'
theme_palette() { # theme [hues] -> the resolver's KEY=VALUE lines for a shipped theme file (os_theme_values)
  local f=$HERE/rootfs/usr/share/os/themes/$1/theme.toml
  g() { sed -n "s/^$1 *= *\"\(#[0-9a-fA-F]*\)\".*/\1/p" "$f" | head -1; }
  printf 'bg=%s\ntile=%s\nedge=%s\nedge_lit=%s\nkey=%s\nkey_hover=%s\ntext=%s\nmuted=%s\nfaint=%s\naccent=%s\n' \
    "$(g desk)" "$(g panel)" "$(g seam)" "$(g seam_lit)" "$(g well)" "$(g well_hover)" "$(g ink)" "$(g ink2)" "$(g ink3)" "$(g needs)"
  [ "${2:-}" = hues ] && printf 'action=%s\nagent=%s\n' "$(g action_text)" "$(g agent_text)"
  return 0
}
for th in paper graphite signal; do
  for hues in "" hues; do
    fresh
    theme_palette $th $hues > "$T/palette"
    OS_THEME_PALETTE=$T/palette run nvim >/dev/null
    label="nvim contrast: $th${hues:+ (its own action/agent hues)}"
    echo "$label"
    if awk "$CONTRAST_AWK" "$XDG_CONFIG_HOME/nvim/colors/os.lua" "$XDG_CONFIG_HOME/nvim/lua/lualine/themes/os.lua"; then
      ok "$label: every pair reaches its ratio"
    else
      bad "$label"
    fi
  done
done
check "nvim: the theme's hues are used when the resolver gives them" grep -qx '  action = "#c8ff2e",' "$XDG_CONFIG_HOME/nvim/colors/os.lua"
check "nvim: signal is a dark scheme" grep -qx 'local light = false' "$XDG_CONFIG_HOME/nvim/colors/os.lua"

# ---- nvim: running instances on "os" reload it (a stand-in nvim records the call; real sockets)
if command -v python3 >/dev/null; then
  fresh
  mkdir -p "$T/bin" "$T/run"
  printf '#!/bin/sh\nprintf "%%s\\n" "$*" >> "%s/calls"\n' "$T" > "$T/bin/nvim"; chmod +x "$T/bin/nvim"
  python3 -c 'import socket,sys
for p in sys.argv[1:]: socket.socket(socket.AF_UNIX).bind(p)' "$T/run/nvim.123.0" "$T/run/nvim.456.0"
  : > "$T/run/nvim.789.0"   # not a socket: skipped
  out=$(PATH=$T/bin:$PATH XDG_RUNTIME_DIR=$T/run TMPDIR=$T/none bash "$BIN" reload-nvim)
  check "nvim reload: both sockets reached, the plain file skipped" test "$out" = 2
  check "nvim reload: one call per socket" bash -c "grep -q -- '--server $T/run/nvim.123.0 --remote-expr' '$T/calls' && grep -q -- '--server $T/run/nvim.456.0 --remote-expr' '$T/calls'"
  check "nvim reload: only an instance on \"os\" switches" \
    test "$(grep -cF 'execute("if get(g:, \"colors_name\", \"\") ==# \"os\" | colorscheme os | endif")' "$T/calls")" = 2
else
  echo "SKIP: nvim reload (no python3 to make sockets)"
fi

# ---- nvim: the shipped config (/usr/share/os/nvim) and os-nvim-setup
SHARE=$HERE/rootfs/usr/share/os/nvim
SETUP=$HERE/rootfs/usr/bin/os-nvim-setup
for f in init.lua lua/config/lazy.lua lua/config/options.lua lua/config/keymaps.lua lua/config/autocmds.lua \
         lua/plugins/theme.lua lua/plugins/icons.lua lua/plugins/offline.lua lua/plugins/ui.lua; do
  lua_check "nvim config: $f is valid Lua" "$SHARE/$f"
done
check "nvim config: LazyVim picks the os colorscheme" grep -q 'colorscheme = os_colors' "$SHARE/lua/plugins/theme.lua"
check "nvim config: tokyonight and catppuccin are not installed" \
  bash -c "grep -q '\"folke/tokyonight.nvim\", enabled = false' '$SHARE/lua/plugins/theme.lua' && grep -q '\"catppuccin/nvim\", name = \"catppuccin\", enabled = false' '$SHARE/lua/plugins/theme.lua'"
check "nvim config: the installer window is in the os colours" grep -q 'install = { colorscheme = { "os", "habamax" } }' "$SHARE/lua/config/lazy.lua"
check "nvim config: offline start falls back to plain Neovim, no exit" \
  bash -c "grep -q 'pcall(vim.cmd.colorscheme, \"os\")' '$SHARE/lua/config/lazy.lua' && ! grep -q 'os.exit' '$SHARE/lua/config/lazy.lua'"
check "nvim config: the LazyVim starter's licence ships with it" grep -q 'Apache License' "$SHARE/LICENSE"
check "nvim config: no Nerd Font by default" grep -qx 'vim.g.os_nerd_font = false' "$SHARE/init.lua"
fresh
NVD=$XDG_CONFIG_HOME/nvim
mkdir -p "$NVD/colors"; printf -- '-- os-theme:generated\n' > "$NVD/colors/os.lua"
out=$(OS_NVIM_SHARE=$SHARE bash "$SETUP")
check "nvim setup: installs into an empty config folder" test "$out" = "installed: $NVD"
check "nvim setup: init.lua and the plugin specs are there" bash -c "cmp -s '$SHARE/init.lua' '$NVD/init.lua' && test -f '$NVD/lua/plugins/theme.lua'"
check "nvim setup: os-theme's colors/os.lua is kept" test "$(cat "$NVD/colors/os.lua")" = "-- os-theme:generated"
check "nvim setup: a second run does nothing" bash -c "OS_NVIM_SHARE='$SHARE' bash '$SETUP' | grep -q '^skipped: '"
mv "$NVD" "$T/nvim.moved"
check "nvim setup: a config the user removed stays removed" bash -c "OS_NVIM_SHARE='$SHARE' bash '$SETUP' | grep -q 'installed once already' && test ! -e '$NVD/init.lua'"
check "nvim setup: --force installs it again" bash -c "OS_NVIM_SHARE='$SHARE' bash '$SETUP' --force | grep -q '^installed: ' && test -f '$NVD/init.lua'"
fresh
NVD=$XDG_CONFIG_HOME/nvim
mkdir -p "$NVD"; printf 'set number\n' > "$NVD/init.vim"
cp -r "$NVD" "$T/own.before"
check "nvim setup: a user's own init.vim is left alone" bash -c "OS_NVIM_SHARE='$SHARE' bash '$SETUP' --force | grep -q 'has a config' && diff -r '$T/own.before' '$NVD'"
fresh
mkdir -p "$T/share/lazy/lazy.nvim"; cp "$SHARE/init.lua" "$T/share/init.lua"
OS_NVIM_SHARE=$T/share bash "$SETUP" >/dev/null
check "nvim setup: the plugin copies (lazy/) are not copied into the config" test ! -e "$XDG_CONFIG_HOME/nvim/lazy"
check "nvim setup: the login hook runs it" grep -q 'bash /usr/bin/os-nvim-setup' "$HERE/rootfs/etc/profile.d/os-nvim.sh"

# ---- firefox: fresh HOME on the image
fresh
image_on
out=$(run firefox)
P=$HOME/.mozilla/firefox/os.default
check "firefox: profiles.ini created" grep -qx 'Path=os.default' "$HOME/.mozilla/firefox/profiles.ini"
check "firefox: profiles.ini default" grep -qx 'Default=1' "$HOME/.mozilla/firefox/profiles.ini"
check "firefox: userChrome.css" test -s "$P/chrome/userChrome.css"
check "firefox: userContent.css" test -s "$P/chrome/userContent.css"
check "firefox: user.js has stylesheets pref" grep -q 'toolkit.legacyUserProfileCustomizations.stylesheets", true' "$P/user.js"
check "firefox: chrome has tile as toolbar bg" grep -q -- "--toolbar-bgcolor: $(val tile) !important" "$P/chrome/userChrome.css"
check "firefox: chrome focus outline is text, no accent" bash -c "grep -q -- '--focus-outline-color: $(val text) ' '$P/chrome/userChrome.css' && ! grep -qi '$(val accent)' '$P/chrome/userChrome.css'"
check "firefox: chrome selectors are :where" bash -c "! grep -E '^[#.a-z]' '$P/chrome/userChrome.css' | grep -v '^:where'"
check "firefox: userContent about:newtab" grep -q 'url("about:newtab")' "$P/chrome/userContent.css"
check "firefox: second run changed=0" test "$(run firefox)" = "changed=0"
sum1=$(cat "$P/chrome/userChrome.css" "$P/chrome/userContent.css" "$P/user.js" | sha256sum)
run firefox >/dev/null
check "firefox: files identical after second run" test "$sum1" = "$(cat "$P/chrome/userChrome.css" "$P/chrome/userContent.css" "$P/user.js" | sha256sum)"
image_off

# ---- firefox: existing profiles.ini is never modified; user CSS kept byte-for-byte
fresh
FF=$HOME/.mozilla/firefox
mkdir -p "$FF/abc.work/chrome"
printf '[General]\nVersion=2\n\n[Profile0]\nName=work\nIsRelative=1\nPath=abc.work\nDefault=1\n' > "$FF/profiles.ini"
cp "$FF/profiles.ini" "$T/ini.before"
USER_CSS='@import url("extra.css");
@namespace url("http://www.mozilla.org/keymaster/gatekeeper/there.is.only.xul");
#urlbar { border-radius: 0 !important; }'
printf '%s\n' "$USER_CSS" > "$FF/abc.work/chrome/userChrome.css"
printf '%s' "$USER_CSS" > "$FF/abc.work/chrome/userContent.css"   # no trailing newline
printf 'user_pref("browser.startup.page", 3);\n' > "$FF/abc.work/user.js"
run firefox >/dev/null
check "firefox: existing profiles.ini untouched" cmp -s "$T/ini.before" "$FF/profiles.ini"
check "firefox: no os.default created next to a real profile" test ! -e "$FF/os.default"
for f in chrome/userChrome.css chrome/userContent.css; do
  n=$(printf '%s' "$USER_CSS" | wc -c)
  check "firefox: $f user text kept byte-for-byte" test "$(head -c "$n" "$FF/abc.work/$f")" = "$USER_CSS"
  check "firefox: $f first line is the user's @import" test "$(head -1 "$FF/abc.work/$f")" = '@import url("extra.css");'
  check "firefox: $f exactly one begin and one end" \
    bash -c "[ \$(grep -cxF '$BEGIN_CSS' '$FF/abc.work/$f') = 1 ] && [ \$(grep -cxF '$END_CSS' '$FF/abc.work/$f') = 1 ]"
  check "firefox: $f block is last" test "$(tail -1 "$FF/abc.work/$f")" = "$END_CSS"
done
check "firefox: user.js keeps user pref first" test "$(head -1 "$FF/abc.work/user.js")" = 'user_pref("browser.startup.page", 3);'
check "firefox: user.js has block" grep -q '^// >>> os-theme:generated' "$FF/abc.work/user.js"
check "firefox: rerun changed=0" test "$(run firefox)" = "changed=0"

# ---- firefox: a palette change updates the block in place; user edits around it survive
printf '\n/* user rule added after the block */\n#nav-bar { color: red; }\n' >> "$FF/abc.work/chrome/userChrome.css"
before_chrome=$(cat "$FF/abc.work/chrome/userChrome.css")
mkdir -p "$XDG_CONFIG_HOME/os"
printf 'bg = "#191918"\ntile = "#222221"\n' > "$XDG_CONFIG_HOME/os/theme.toml"
out=$(run firefox)
CSS=$FF/abc.work/chrome/userChrome.css
check "firefox: palette change reports changes" test "$out" != "changed=0"
check "firefox: new bg in block" grep -q -- '--lwt-accent-color: #191918 !important' "$CSS"
check "firefox: new tile in block" grep -q -- '--toolbar-bgcolor: #222221 !important' "$CSS"
check "firefox: old bg gone" bash -c "! grep -q -- '$(val bg)' '$CSS'"
check "firefox: still one begin / one end" \
  bash -c "[ \$(grep -cxF '$BEGIN_CSS' '$CSS') = 1 ] && [ \$(grep -cxF '$END_CSS' '$CSS') = 1 ]"
check "firefox: user text after the block survives" grep -qx '#nav-bar { color: red; }' "$CSS"
check "firefox: user text before the block survives" test "$(head -c "$(printf '%s' "$USER_CSS" | wc -c)" "$CSS")" = "$USER_CSS"
check "firefox: unrelated content unchanged" test "$(wc -l < "$CSS")" = "$(printf '%s\n' "$before_chrome" | wc -l)"
check "firefox: palette rerun changed=0" test "$(run firefox)" = "changed=0"

# ---- XDG profile dir is read too
fresh
mkdir -p "$XDG_CONFIG_HOME/mozilla/firefox/x.def"
printf '[Profile0]\nName=x\nIsRelative=1\nPath=x.def\nDefault=1\n' > "$XDG_CONFIG_HOME/mozilla/firefox/profiles.ini"
run firefox >/dev/null
check "firefox: XDG profile themed" test -s "$XDG_CONFIG_HOME/mozilla/firefox/x.def/chrome/userChrome.css"
check "firefox: no ~/.mozilla profiles.ini invented when XDG one exists" test ! -e "$HOME/.mozilla/firefox/profiles.ini"

# ---- package install (no image marker): no Firefox profile invented, no system targets, whatever sudo allows
fresh
out=$(run firefox)
check "package: Firefox never ran, no profiles.ini made" test ! -e "$HOME/.mozilla/firefox/profiles.ini"
check "package: Firefox never ran, no os.default made" test ! -e "$HOME/.mozilla/firefox/os.default"
check "package: firefox render changed=0" test "$out" = "changed=0"
# A sudo that would let anything through (sudo -n true succeeds) and logs every call.
FAKE=$T/fakebin; mkdir -p "$FAKE"
printf '#!/bin/sh\necho "$*" >> "%s/sudo.log"\nexit 0\n' "$T" > "$FAKE/sudo"
printf '#!/bin/sh\nexit 0\n' > "$FAKE/os-icons"
chmod 755 "$FAKE/sudo" "$FAKE/os-icons"
sys_env() { env -u DBUS_SESSION_BUS_ADDRESS -u WAYLAND_DISPLAY -u HYPRLAND_INSTANCE_SIGNATURE \
  PATH="$FAKE:$PATH" XDG_RUNTIME_DIR="$T/run" TMPDIR="$T" "$@"; }
mkdir -p "$T/run"
sys_env bash "$BIN" auto >/dev/null 2>&1
check "package: auto with passwordless sudo calls no sudo" test ! -e "$T/sudo.log"
out=$(sys_env bash "$BIN" apply 2>/dev/null)
check "package: apply reports system=skipped" grep -qx 'system=skipped' <<<"$out"
check "package: apply with passwordless sudo calls no sudo" test ! -e "$T/sudo.log"
check "package: user targets still rendered" test -s "$XDG_CONFIG_HOME/gtk-3.0/gtk.css"
out=$(bash "$BIN" system 2>&1); rc=$?
check "package: system refuses without the marker" test "$rc" != 0
check "package: system names the marker" grep -q 'not the OS image' <<<"$out"
image_on
rm -f "$HOME/.local/state/os/theme.hash"
sys_env bash "$BIN" auto >/dev/null 2>&1
for _ in $(seq 30); do grep -qs 'system --user-file' "$T/sudo.log" && break; sleep 0.1; done   # started in the background
check "image: auto runs the system render through sudo" grep -q 'system --user-file' "$T/sudo.log"
image_off

# ---- obsidian: fresh HOME creates ~/Notes, registers it, themes it
unset OS_NOTES_VAULT
fresh
run obsidian >/dev/null
V=$HOME/Notes
OBS=$XDG_CONFIG_HOME/obsidian/obsidian.json
check "obsidian: Welcome.md created" test -s "$V/Welcome.md"
check "obsidian: Welcome.md has a wikilink, a tag and a task" bash -c "grep -q '\[\[' '$V/Welcome.md' && grep -q '#inbox' '$V/Welcome.md' && grep -q -- '- \[ \]' '$V/Welcome.md'"
check "obsidian: shipped palette is light, theme moonstone" grep -q '"theme": "moonstone"' "$V/.obsidian/appearance.json"
check "obsidian: os snippet enabled" grep -q '"enabledCssSnippets": \["os"\]' "$V/.obsidian/appearance.json"
check "obsidian: os.css markers" bash -c "grep -qxF '$BEGIN_CSS' '$V/.obsidian/snippets/os.css' && grep -qxF '$END_CSS' '$V/.obsidian/snippets/os.css'"
check "obsidian: os.css has the bg value" grep -q -- "--background-primary: $(val bg);" "$V/.obsidian/snippets/os.css"
check "obsidian: os.css has no shadow" grep -q -- '--shadow-l: none;' "$V/.obsidian/snippets/os.css"
check "obsidian: obsidian.json registers the vault" grep -qE "^\{\"vaults\":\{\"[0-9a-f]{16}\":\{\"path\":\"$V\",\"ts\":[0-9]+,\"open\":true\}\}\}$" "$OBS"
check "obsidian: second run changed=0" test "$(run obsidian)" = "changed=0"
# deleting the vault later does not bring it back
rm -rf "$T/home/Notes"
run obsidian >/dev/null
check "obsidian: deleted vault is not recreated" test ! -e "$T/home/Notes"

# ---- obsidian: an existing Obsidian vault wins; nothing is created elsewhere
fresh
mkdir -p "$T/MyVault" "$T/Old"
mkdir -p "$XDG_CONFIG_HOME/obsidian"
printf '{\n  "vaults": {\n    "aaaaaaaaaaaaaaaa": {\n      "path": "%s",\n      "ts": 1700000000999\n    },\n    "bbbbbbbbbbbbbbbb": {\n      "path": "%s",\n      "ts": 1600000000000,\n      "open": true\n    }\n  }\n}\n' "$T/Old" "$T/MyVault" > "$XDG_CONFIG_HOME/obsidian/obsidian.json"
run obsidian >/dev/null
check "obsidian: snippet goes into the open vault" test -s "$T/MyVault/.obsidian/snippets/os.css"
check "obsidian: other vault untouched" test ! -e "$T/Old/.obsidian"
check "obsidian: ~/Notes not created" test ! -e "$HOME/Notes"
check "obsidian: no Welcome.md in a user vault" test ! -e "$T/MyVault/Welcome.md"
# no open vault: the newest existing one
sed -i '/"open"/d; s/"ts": 1600000000000,/"ts": 1600000000000/' "$XDG_CONFIG_HOME/obsidian/obsidian.json"
run obsidian >/dev/null
check "obsidian: newest vault when none is open" test -s "$T/Old/.obsidian/snippets/os.css"
# a missing path is never created
printf '{"vaults":{"cccccccccccccccc":{"path":"%s/Nope","ts":1,"open":true}}}' "$T" > "$XDG_CONFIG_HOME/obsidian/obsidian.json"
rm -rf "$T/home/Notes" "$T/home/.local/state" 2>/dev/null
run obsidian >/dev/null
check "obsidian: a missing registered vault is not created" test ! -e "$T/Nope"
# OS_NOTES_VAULT wins over everything
mkdir -p "$T/Env"
OS_NOTES_VAULT=$T/Env run obsidian >/dev/null
check "obsidian: OS_NOTES_VAULT wins" test -s "$T/Env/.obsidian/snippets/os.css"

# ---- obsidian: the user's CSS around the block survives
fresh
mkdir -p "$HOME/Notes/.obsidian/snippets"
printf '.mine { color: red; }\n\n' > "$HOME/Notes/.obsidian/snippets/os.css"
run obsidian >/dev/null
printf '\n.after { margin: 0; }' >> "$HOME/Notes/.obsidian/snippets/os.css"
cp "$HOME/Notes/.obsidian/snippets/os.css" "$T/css.before"
run obsidian >/dev/null
check "obsidian: user css before and after the block kept byte for byte" cmp -s "$T/css.before" "$HOME/Notes/.obsidian/snippets/os.css"
mkdir -p "$XDG_CONFIG_HOME/os"
printf 'bg = "#191918"\ntile = "#222221"\n' > "$XDG_CONFIG_HOME/os/theme.toml"
run obsidian >/dev/null
CSS=$HOME/Notes/.obsidian/snippets/os.css
check "obsidian: palette change updates the block" grep -q -- '--background-primary: #191918;' "$CSS"
check "obsidian: user css survives a palette change" bash -c "head -1 '$CSS' | grep -qx '.mine { color: red; }' && tail -1 '$CSS' | grep -qx '.after { margin: 0; }'"

# ---- obsidian: appearance.json belongs to the user once they change the theme
fresh
mkdir -p "$HOME/Notes/.obsidian"
printf '{"theme":"obsidian","baseFontSize":18,"cssTheme":"Minimal"}\n' > "$HOME/Notes/.obsidian/appearance.json"
cp "$HOME/Notes/.obsidian/appearance.json" "$T/ap.before"
run obsidian >/dev/null
check "obsidian: a theme we never wrote is left byte for byte" cmp -s "$T/ap.before" "$HOME/Notes/.obsidian/appearance.json"
fresh
run obsidian >/dev/null          # we write moonstone
AP=$HOME/Notes/.obsidian/appearance.json
sed -i 's/"cssTheme": ""/"cssTheme": "", "baseFontSize": 17/' "$AP"
mkdir -p "$XDG_CONFIG_HOME/os"
printf 'bg = "#191918"\ntile = "#222221"\n' > "$XDG_CONFIG_HOME/os/theme.toml"
run obsidian >/dev/null
check "obsidian: our own theme value follows a dark palette" grep -q '"theme": "obsidian"' "$AP"
check "obsidian: other keys stay" grep -q '"baseFontSize": 17' "$AP"
check "obsidian: snippets list stays" grep -q '"enabledCssSnippets": \["os"\]' "$AP"
printf 'bg = "#e3e1db"\ntile = "#eceae4"\n' > "$XDG_CONFIG_HOME/os/theme.toml"
sed -i 's/"theme": "obsidian"/"theme": "moonstone"/' "$AP"     # the user picks moonstone by hand
printf 'bg = "#191918"\ntile = "#222221"\n' > "$XDG_CONFIG_HOME/os/theme.toml"
cp "$AP" "$T/ap.user"
run obsidian >/dev/null
check "obsidian: a user-chosen theme survives a palette change" cmp -s "$T/ap.user" "$AP"

# ---- developer tools: starship, bat, lazygit, tools.sh
py_ok() { command -v python3 >/dev/null && python3 -c "$1" >/dev/null 2>&1; }
toml_check() { # name file
  if py_ok 'import tomllib'; then
    if python3 -c 'import sys,tomllib; tomllib.load(open(sys.argv[1],"rb"))' "$2" >/dev/null 2>&1; then ok "$1"; else bad "$1"; fi
  else echo "SKIP: $1 (no python3 with tomllib here)"; fi
}
yaml_check() { # name file
  if py_ok 'import yaml'; then
    if python3 -c 'import sys,yaml; yaml.safe_load(open(sys.argv[1]))' "$2" >/dev/null 2>&1; then ok "$1"; else bad "$1"; fi
  elif command -v yq >/dev/null; then
    if yq '.' "$2" >/dev/null 2>&1; then ok "$1"; else bad "$1"; fi
  else echo "SKIP: $1 (no python3 yaml or yq here)"; fi
}
xml_check() { # name file
  if command -v xmllint >/dev/null; then
    if xmllint --noout "$2" >/dev/null 2>&1; then ok "$1"; else bad "$1"; fi
  elif py_ok 'import xml.etree.ElementTree'; then
    if python3 -c 'import sys,xml.etree.ElementTree as E; E.parse(sys.argv[1])' "$2" >/dev/null 2>&1; then ok "$1"; else bad "$1"; fi
  else echo "SKIP: $1 (no xmllint or python3 here)"; fi
}
fresh
out=$(run tools)
TD=$XDG_CONFIG_HOME
check "tools: render prints changed=4" test "$out" = "changed=4"
for f in os/theme/tools.sh starship.toml bat/themes/os.tmTheme lazygit/os-theme.yml; do
  check "tools: $f carries the marker" grep -q 'os-theme:generated' "$TD/$f"
done
check "tools: tools.sh parses" bash -n "$TD/os/theme/tools.sh"
check "tools: tools.sh does nothing in a non-interactive shell" bash -c ". '$TD/os/theme/tools.sh'; test -z \"\${FZF_DEFAULT_OPTS:-}\""
check "tools: tools.sh never aliases cat" bash -c "! grep -q 'alias cat' '$TD/os/theme/tools.sh'"
check "tools: fzf colours carry the text value" grep -qF -- "fg+:$(val text)," "$TD/os/theme/tools.sh"
check "tools: fzf colours carry the accent value" grep -qF -- "hl:$(val accent)," "$TD/os/theme/tools.sh"
check "tools: EZA_COLORS is set only when unset" grep -qF 'EZA_COLORS="${EZA_COLORS:-reset:' "$TD/os/theme/tools.sh"
check "tools: lazygit config is added in front of the user's" grep -qF 'LG_CONFIG_FILE+=",' "$TD/os/theme/tools.sh"
check "starship: directory style is the text value" grep -qx "style = \"$(val text)\"" "$TD/starship.toml"
check "starship: error arrow is the accent value" grep -qF "error_symbol = \"[›]($(val accent))\"" "$TD/starship.toml"
check "starship: prompt is dir, branch, state, status, arrow" grep -qF 'format = "$directory$git_branch$git_status$status$character"' "$TD/starship.toml"
toml_check "starship: toml parses (light)" "$TD/starship.toml"
check "bat: theme foreground is the text value" grep -qF "<key>foreground</key><string>$(val text)</string>" "$TD/bat/themes/os.tmTheme"
check "bat: theme has no background of its own" bash -c "! grep -q '<key>background</key>' '$TD/bat/themes/os.tmTheme'"
xml_check "bat: tmTheme parses (light)" "$TD/bat/themes/os.tmTheme"
check "lazygit: activeBorderColor is the text value" grep -qF "      - '$(val text)'" "$TD/lazygit/os-theme.yml"
check "lazygit: unstaged changes use the accent" grep -A1 -x '    unstagedChangesColor:' "$TD/lazygit/os-theme.yml" | grep -qF "'$(val accent)'"
yaml_check "lazygit: yaml parses (light)" "$TD/lazygit/os-theme.yml"
check "tools: second run changed=0" test "$(run tools)" = "changed=0"
LIGHT_ST=$(cat "$TD/starship.toml")
# dark palette: every output changes with it
mkdir -p "$TD/os"
printf 'bg = "#191918"\ntile = "#222221"\ntext = "#ecebe6"\nmuted = "#9a9a95"\nfaint = "#5c5c58"\naccent = "#ff4d3d"\n' > "$TD/os/theme.toml"
out=$(run tools)
check "tools: a dark palette rewrites all four" test "$out" = "changed=4"
check "starship: dark text value in the toml" grep -qx 'style = "#ecebe6"' "$TD/starship.toml"
check "starship: dark toml differs from light" test "$LIGHT_ST" != "$(cat "$TD/starship.toml")"
check "tools: dark accent in the fzf colours" grep -qF -- 'hl:#ff4d3d,' "$TD/os/theme/tools.sh"
check "lazygit: dark text in the theme" grep -qF "'#ecebe6'" "$TD/lazygit/os-theme.yml"
toml_check "starship: toml parses (dark)" "$TD/starship.toml"
xml_check "bat: tmTheme parses (dark)" "$TD/bat/themes/os.tmTheme"
yaml_check "lazygit: yaml parses (dark)" "$TD/lazygit/os-theme.yml"
check "tools: dark rerun changed=0" test "$(run tools)" = "changed=0"

# the user's own files stay byte for byte
fresh
TD=$XDG_CONFIG_HOME
mkdir -p "$TD/lazygit" "$TD/bat/themes" "$TD/fzf"
printf '[character]\nsuccess_symbol = "$ "\n' > "$TD/starship.toml"
printf 'gui:\n  nerdFontsVersion: "3"\n' > "$TD/lazygit/config.yml"
printf '%s\n' '--theme="Nord"' > "$TD/bat/config"
printf '<plist>mine</plist>\n' > "$TD/bat/themes/os.tmTheme"
printf 'my own\n' > "$TD/lazygit/os-theme.yml"
printf 'export FZF_DEFAULT_OPTS=--height=40%%\n' > "$TD/fzf/mine.sh"
cp -r "$TD" "$T/tools.before"
out=$(run tools 2>/dev/null)
check "tools: user-owned starship, bat theme and lazygit files untouched, nothing else of theirs touched" \
  bash -c "cd '$T/tools.before' && for f in starship.toml lazygit/config.yml bat/config bat/themes/os.tmTheme lazygit/os-theme.yml fzf/mine.sh; do cmp -s \"\$f\" '$TD'/\$f || exit 1; done"
check "tools: only tools.sh is new beside the user's files" test "$out" = "changed=1"
check "tools: user's lazygit config is listed after ours" grep -qF "LG_CONFIG_FILE+=\",$TD/lazygit/config.yml\"" "$TD/os/theme/tools.sh"
cp "$TD/starship.toml" "$T/st.keep"
run tools >/dev/null 2>&1
check "tools: a second run leaves starship.toml byte for byte" cmp -s "$T/st.keep" "$TD/starship.toml"
# bash.sh hands the prompt to starship when it is installed, and sources tools.sh
fresh
bash "$BIN" render tools >/dev/null
check "bash.sh: sources tools.sh" bash -c "grep -n 'theme/tools.sh' '$BIN' | grep -q 'os/theme/tools.sh'"
check "bash.sh: own prompt is skipped when starship exists" bash -c "grep -qF 'if ! command -v starship' '$BIN'"

# ---- hypridle: the screen goes off sooner on battery only; suspend is battery-only
fresh
run hypridle >/dev/null 2>&1
HI=$XDG_CONFIG_HOME/hypr/hypridle.conf
check "hypridle: battery screen off at 300 s, gated by the power mode" \
  bash -c "grep -A2 'timeout = 300' '$HI' | grep -qF 'on-timeout = /usr/bin/os-power on-battery && hyprctl dispatch'"
check "hypridle: plugged-in screen off unchanged at 600 s" \
  bash -c "grep -A1 'timeout = 600' '$HI' | grep -qF 'on-timeout = hyprctl dispatch'"
check "hypridle: suspend on battery only, at 900 s" \
  bash -c "grep -A1 'timeout = 900' '$HI' | grep -qF '/usr/bin/os-power on-battery && systemctl suspend'"
mkdir -p "$XDG_CONFIG_HOME/os"
printf 'idle_screen_off_battery = 0\n' > "$XDG_CONFIG_HOME/os/theme.toml"
run hypridle >/dev/null 2>&1
check "hypridle: 0 drops the battery listener" bash -c "! grep -q 'on-battery && hyprctl' '$HI'"

# ---- system policies
fresh
mkdir -p "$T/root"
bash "$BIN" system --root "$T/root" >/dev/null 2>&1
check "policies: stylesheets pref present" grep -q '"toolkit.legacyUserProfileCustomizations.stylesheets": { "Value": true, "Status": "default" }' "$T/root/etc/firefox/policies/policies.json"
check "policies: telemetry policy kept" grep -q '"DisableTelemetry": true' "$T/root/etc/firefox/policies/policies.json"

# ---- the colour theme's palette: defaults < the theme (resolver or OS_THEME_PALETTE) < user overrides
fresh
printf 'bg=#101010
text=#fafafa
bogus=#ffffff
accent=red
font_sans=Bad;Font
gtk_theme=adw-gtk3-dark
' > "$T/palette"
out=$(OS_THEME_PALETTE=$T/palette bash "$BIN" get bg text accent gtk_theme font_sans)
check "palette: the theme's colours win over the defaults" test "$(sed -n 1,2p <<<"$out")" = "$(printf 'bg=#101010
text=#fafafa')"
check "palette: a bad value is skipped, the default stays" grep -qx "accent=$(val accent)" <<<"$out"
check "palette: a bad font is skipped" grep -qx "font_sans=$(val font_sans)" <<<"$out"
check "palette: gtk_theme comes from the theme" grep -qx "gtk_theme=adw-gtk3-dark" <<<"$out"
OS_THEME_PALETTE=$T/palette run btop >/dev/null
check "palette: btop follows the theme" grep -qx 'theme\[main_bg\]="#101010"' "$XDG_CONFIG_HOME/btop/themes/os.theme"
mkdir -p "$XDG_CONFIG_HOME/os"
printf 'bg = "#222222"
radius = 9
' > "$XDG_CONFIG_HOME/os/theme.toml"
check "palette: a user override wins over the theme" test "$(OS_THEME_PALETTE=$T/palette bash "$BIN" get bg)" = "bg=#222222"
printf '# os-theme:generated
bg = "#303030"
' > "$T/palette.toml"
check "palette: palette.toml's form is read too" test "$(OS_THEME_PALETTE=$T/palette.toml bash "$BIN" get text)" = "text=$(val text)"
rm -f "$XDG_CONFIG_HOME/os/theme.toml"
check "palette: palette.toml's colour" test "$(OS_THEME_PALETTE=$T/palette.toml bash "$BIN" get bg)" = "bg=#303030"
# unset drops overrides only (nothing applied with --no-apply); set to the theme's value is no override.
printf 'bg = "#222222"
radius = 9
' > "$XDG_CONFIG_HOME/os/theme.toml"
OS_THEME_PALETTE=$T/palette bash "$BIN" unset bg --no-apply >/dev/null
check "unset: the override is gone" bash -c "! grep -q '^bg' '$XDG_CONFIG_HOME/os/theme.toml'"
check "unset: other overrides stay" grep -qx 'radius = 9' "$XDG_CONFIG_HOME/os/theme.toml"
check "unset: the theme shows again" test "$(OS_THEME_PALETTE=$T/palette bash "$BIN" get bg)" = "bg=#101010"
check "unset: an unknown key fails with 2" bash -c "bash '$BIN' unset glow --no-apply >/dev/null 2>&1; [ \$? = 2 ]"
OS_THEME_PALETTE=$T/palette bash "$BIN" set text=#fafafa --no-apply >/dev/null
check "set: the theme's own value writes no override" bash -c "! grep -q '^text' '$XDG_CONFIG_HOME/os/theme.toml'"

# ---- the real resolver (os-ui's theme files through os-settings), when one is given
if [ -n "${OS_THEME_TEST_RESOLVER:-}" ]; then
  fresh
  export OS_THEMES_DIR=$HERE/rootfs/usr/share/os/themes
  mkdir -p "$XDG_CONFIG_HOME/os"
  printf '{"theme": "graphite"}
' > "$HOME/.config/os/settings.json"
  out=$(OS_THEME_RESOLVE=$OS_THEME_TEST_RESOLVER bash "$BIN" get bg text raised gtk_theme)
  check "resolver: graphite's palette" test "$out" = "$(printf 'bg=#191918
text=#eceae4
raised=#262624
gtk_theme=adw-gtk3-dark')"
  # A theme of the user's own: extends graphite, its own action and alarm red, a terminal colour.
  mkdir -p "$HOME/.config/os/themes/midnight"
  printf 'extends = "graphite"
[colors]
desk = "#0b0c10"
needs = "#ff3355"
[apps]
ansi_1 = "#ff3355"
' > "$HOME/.config/os/themes/midnight/theme.toml"
  printf '{"theme": "midnight"}
' > "$HOME/.config/os/settings.json"
  out=$(OS_THEME_RESOLVE=$OS_THEME_TEST_RESOLVER bash "$BIN" get bg accent ansi_1 text)
  check "resolver: a user theme's palette" test "$out" = "$(printf 'bg=#0b0c10
accent=#ff3355
ansi_1=#ff3355
text=#eceae4')"
  OS_THEME_RESOLVE=$OS_THEME_TEST_RESOLVER run btop >/dev/null
  check "resolver: btop follows the user theme" grep -qx 'theme\[main_bg\]="#0b0c10"' "$XDG_CONFIG_HOME/btop/themes/os.theme"
  # Paper resolves to exactly the shipped defaults: nothing changes for anyone on the default theme.
  printf '{"theme": "paper"}
' > "$HOME/.config/os/settings.json"
  for k in bg tile edge edge_lit key key_hover raised text muted faint accent gtk_theme; do
    [ "$(OS_THEME_RESOLVE=$OS_THEME_TEST_RESOLVER bash "$BIN" get $k)" = "$k=$(val $k)" ] || bad "resolver: paper's $k is the shipped default"
  done
  ok "resolver: paper is the shipped defaults"
  unset OS_THEMES_DIR
else
  echo "SKIP: the real resolver (set OS_THEME_TEST_RESOLVER=/path/to/os-settings)"
fi

echo
if [ "$FAILS" -eq 0 ]; then echo "ALL PASS"; else echo "$FAILS FAILED"; exit 1; fi

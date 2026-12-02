# Read-only probe for the workspaces design review. No dispatches, no config changes.
export XDG_RUNTIME_DIR=/run/user/1000
export WAYLAND_DISPLAY=$(cd /run/user/1000 && ls -t | grep -E '^wayland-[0-9]+$' | head -1)
export HYPRLAND_INSTANCE_SIGNATURE=$(ls -t /run/user/1000/hypr | head -1)
HB=/usr/bin/Hyprland
hyprctl version | head -1
echo "== instances"; ls -la /run/user/1000/hypr; hyprctl instances -j 2>&1 | head -20
echo "== window object fields"
hyprctl repl 'local w=hl.get_windows()[1] if not w then return "no windows" end local o={} for k,v in pairs(w) do o[#o+1]=k.."="..type(v) end table.sort(o) return table.concat(o," ")'
hyprctl repl 'local w=hl.get_windows()[1] if not w or not w.workspace then return "no ws" end local o={} for k,v in pairs(w.workspace) do o[#o+1]=k.."="..tostring(v) end return table.concat(o," ")'
echo "== hl.on event names / layout strings"
strings "$HB" | grep -E '^(hyprland\.|workspace\.|window\.|config\.|monitor\.)[a-z_.]+$' | sort -u | head -60
echo "== match keys"
strings "$HB" | grep -iE 'match.*(workspace|modal)|on_workspace|unknown match|invalid match' | sort -u | head -30
strings "$HB" | grep -E '^(class|title|initial_class|initial_title|tag|xwayland|float|fullscreen|pin|focus|group|modal|workspace|content|xdg_tag|fullscreen_state_client|fullscreen_state_internal)$' | sort -u | tr '\n' ' '; echo
echo "== layout ctx strings"
strings "$HB" | grep -E 'recalculate|layout_msg|grid_cell|ctx\.|targets|hl\.layout' | sort -u | head -40
echo "== hl.on multiple handlers / exec_cmd env"
strings "$HB" | grep -E 'hl\.on|hl\.exec_cmd' | sort -u | head -20
echo "== hyprland.log size"; ls -la /run/user/1000/hypr/*/hyprland.log 2>/dev/null; df -h /run/user/1000 / | cat
echo "== socket request form (hyprctl strace-free check): flags"
strings /usr/bin/hyprctl | grep -E '^(/|j/|\[\[BATCH\]\])|dispatch|eval' | sort -u | head -30
echo "== opencode version and permission schema hints"
command -v opencode && opencode --version 2>/dev/null | head -1
ls ~/.config/opencode 2>/dev/null; grep -n '"permission"' -A25 ~/.config/opencode/opencode.json 2>/dev/null | head -40
echo "== firefox"; command -v firefox || echo none
echo "== systemd user"; systemctl --user is-system-running 2>&1 | head -1
echo "== os-shell inbox path"; ls -la ~/.local/state/os-shell/ 2>/dev/null | head

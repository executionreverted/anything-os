# Read-only probe of Hyprland 0.57 workspace/IPC facilities for the workspaces design.
# Changes nothing: queries, Lua introspection through `hyprctl repl` (no dispatches), binary strings.
# Usage: bash remote-ws-probe-hyprland.sh [section]   (sections: basic, lua, strings, events)
export XDG_RUNTIME_DIR=/run/user/1000
export WAYLAND_DISPLAY=$(cd /run/user/1000 && ls -t | grep -E '^wayland-[0-9]+$' | head -1)
export HYPRLAND_INSTANCE_SIGNATURE=$(ls -t /run/user/1000/hypr | head -1)
sec="${1:-all}"
HB=/usr/bin/Hyprland

if [ "$sec" = basic ] || [ "$sec" = all ]; then
  echo "== version"; hyprctl version | head -1
  echo "== activeworkspace"; hyprctl activeworkspace -j
  echo "== workspaces"; hyprctl workspaces -j
  echo "== workspacerules"; hyprctl workspacerules -j
  echo "== clients"; hyprctl clients -j | jq -c '.[] | {address,class,title,pid,floating,ws:.workspace.name,at,size}'
  echo "== layouts"; hyprctl layouts
  echo "== monitors"; hyprctl monitors -j | jq -c '.[] | {name,width,height,scale,activeWorkspace,reserved}'
fi

if [ "$sec" = lua ] || [ "$sec" = all ]; then
  echo "== lua: dsp namespaces"
  hyprctl repl 'local o={} for k,v in pairs(hl.dsp) do o[#o+1]=k.."("..type(v)..")" end table.sort(o) return table.concat(o," ")'
  for ns in window workspace group cursor; do
    printf 'hl.dsp.%s: ' $ns
    hyprctl repl "local o={} for k in pairs(hl.dsp.$ns or {}) do o[#o+1]=k end table.sort(o) return table.concat(o,' ')"
  done
  echo "== lua: hl top-level"
  hyprctl repl 'local o={} for k,v in pairs(hl) do o[#o+1]=k end table.sort(o) return table.concat(o," ")'
  echo "== lua: hl.layout"
  hyprctl repl 'local o={} for k in pairs(hl.layout or {}) do o[#o+1]=k end table.sort(o) return table.concat(o," ")'
  echo "== lua: active workspace via API"
  hyprctl repl 'local w=hl.get_active_workspace() return w.name.." id="..tostring(w.id).." layout="..w.tiled_layout.." windows="..w.windows'
  echo "== lua: windows via API"
  hyprctl repl 'local o={} for _,w in ipairs(hl.get_windows()) do o[#o+1]=w.class.."/"..w.pid.."/"..w.address.."/"..tostring(w.floating).."/"..w.stable_id end return table.concat(o,"  ")'
  echo "== lua: get_config"
  hyprctl repl 'return tostring(hl.get_config("general.layout"))'
fi

if [ "$sec" = strings ] || [ "$sec" = all ]; then
  echo "== strings: dispatcher arg errors"
  strings "$HB" | grep -E '^(hl\.dsp|hl\.window|hl\.workspace|hl\.layout|hl\.exec|hl\.focus|hl\.timer|hl\.on)' | sort -u | head -200
  echo "== strings: window/workspace dispatcher messages"
  strings "$HB" | grep -E '(window\.move|window\.resize|window\.float|window\.swap|workspace\.rename|layout\(|exec_cmd|movetoworkspace|silent|follow)' | grep -vE '^\s*(float|vec|uniform)' | sort -u | head -120
  echo "== strings: layout messages"
  strings "$HB" | grep -E '^(togglesplit|swapsplit|splitratio|preselect|movetoroot|orientation|mfact|swapwithmaster|addmaster|removemaster|cyclenext|focusmaster|rollnext|colresize|movecoltoworkspace|fit|promote|swapnext)' | sort -u | head -60
  echo "== strings: window rule effect names"
  strings "$HB" | grep -E '^(no_initial_focus|suppress_event|workspace|tile|float|size|move|center|pseudo|monitor|fullscreen|maximize|pin|group|content|stay_focused|persistent_size|focus_on_activate|tag|min_size|max_size|opacity|no_focus|xray|render_unfocused|scroll_mouse|idle_inhibit|initial_class|initial_title|xdg_tag|on_workspace|focus|modal)$' | sort -u
  echo "== strings: window rule match keys / errors"
  strings "$HB" | grep -E 'hl\.window_rule|window_rule' | sort -u | head -40
fi

if [ "$sec" = events ] || [ "$sec" = all ]; then
  echo "== event socket names (strings)"
  strings "$HB" | grep -E '^[a-z0-9]+(v2|v3)?$' | grep -E '^(workspace|workspacev2|focusedmon|focusedmonv2|activewindow|activewindowv2|openwindow|closewindow|movewindow|movewindowv2|createworkspace|createworkspacev2|destroyworkspace|destroyworkspacev2|renameworkspace|activespecial|activespecialv2|changefloatingmode|windowtitle|windowtitlev2|urgent|configreloaded|pin|minimized|moveworkspace|moveworkspacev2|openlayer|closelayer|fullscreen|submap|bell)$' | sort -u
  echo "== event socket, passive 3s"
  timeout 3 python3 -c "
import socket,os,sys
s=socket.socket(socket.AF_UNIX);s.connect(os.environ['XDG_RUNTIME_DIR']+'/hypr/'+os.environ['HYPRLAND_INSTANCE_SIGNATURE']+'/.socket2.sock')
while True:
  d=s.recv(4096)
  if not d: break
  sys.stdout.write(d.decode(errors='replace')); sys.stdout.flush()
"
  echo "(end of events)"
fi
echo "== done"

# Lists Hyprland's Lua dispatchers (read-only): writes them to /tmp/dsp.txt from inside Hyprland's Lua.
export XDG_RUNTIME_DIR=/run/user/1000
export HYPRLAND_INSTANCE_SIGNATURE=$(ls -t /run/user/1000/hypr | head -1)
rm -f /tmp/dsp.txt
hyprctl eval 'local out={} local function walk(p,t) for k,v in pairs(t) do if type(v)=="table" then walk(p..k..".",v) else out[#out+1]=p..k end end end walk("hl.dsp.",hl.dsp) table.sort(out) local f=io.open("/tmp/dsp.txt","w") if f then f:write(table.concat(out,"\n")) f:close() end'
cat /tmp/dsp.txt 2>/dev/null || echo "no io in hyprland lua"

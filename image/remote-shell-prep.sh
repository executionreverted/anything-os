# Before remote-restart.sh: drop stale files staged by other work so only os-shell / os-mcp get installed.
rm -f /tmp/os-term.new /tmp/hyprland.lua.new
ls -la /tmp/os-shell.new /tmp/os-mcp.new

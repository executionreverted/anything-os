# Post-deploy check: binaries installed, disk space, theme tool through os-mcp, reserved ids.
ls -la /usr/local/bin/os-shell /usr/local/bin/os-mcp /usr/local/bin/os-term /usr/local/bin/os-files /usr/local/bin/os-settings /usr/local/bin/os-theme 2>&1 | awk '{print $5, $9}'
df -h / | tail -1
printf '%s\n' \
 '{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"theme","arguments":{"action":"get","keys":["accent","radius"]}}}' \
 '{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"theme","arguments":{"action":"set","values":{"radius":99},"apply":false}}}' \
 '{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"render_ui","arguments":{"id":"os-clock","title":"x","spec":{"type":"Text","props":{"text":"x"}}}}}' \
 | os-mcp 2>&1 | cut -c1-220
pgrep -a os-shell | head -1
ps -eo stat,comm --ppid "$(pgrep -x os-shell | head -1)" 2>/dev/null | grep -c '^Z' | sed 's/^/zombie children: /'

# Checks the attic through os-mcp (as the agent would) and screenshots the current screen.
# Does not close any window: the user may be working in the VM.
export XDG_RUNTIME_DIR=/run/user/1000
export WAYLAND_DISPLAY=$(cd /run/user/1000 && ls -t | grep -E '^wayland-[0-9]+$' | head -1)
rm -rf ~/attic/*-attic-probe.txt
echo "temp" > /tmp/attic-probe.txt
printf '%s\n' '{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"discard","arguments":{"path":"/tmp/attic-probe.txt","reason":"test"}}}' \
  '{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"list_attic","arguments":{}}}' | os-mcp 2>&1 | head -c 700; echo
ls /tmp/attic-probe.txt 2>&1
hyprctl clients | grep -E "class|title" | head

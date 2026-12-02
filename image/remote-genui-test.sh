# Generative UI end-to-end test: write a request to the inbox, wait for the agent to finish, show the artifact and the screen.
# Usage: bash remote-genui-test.sh "<request>"
# All arguments are joined (because PowerShell 5.1 strips the quotes).
PROMPT="${*:-Show the system health status on my screen as a panel.}"
LOG=~/.local/state/os-shell.log
command -v grim >/dev/null || sudo pacman -S --noconfirm --needed grim >/dev/null 2>&1
before=$(grep -ac '\[prompt done\]' "$LOG")
echo "$PROMPT" >> ~/.local/state/os-shell/inbox
for i in $(seq 1 120); do
  sleep 1
  now=$(grep -ac '\[prompt done\]' "$LOG")
  [ "$now" -gt "$before" ] && break
done
echo "== duration: ${i}s"
grep -aE '\[inbox\]|\[system\]|\[agent\]|\[canvas\]|\[prompt done\]' "$LOG" | sed 's/^\[[^]]*\] *//' | tail -n 8
echo "== artifacts"
for f in ~/artifacts/*/view.json; do [ -f "$f" ] && echo "$f: $(jq -c '{title, placement, width, types: [.spec | .. | objects | .type? // empty]}' "$f")"; done
sleep 2
XDG_RUNTIME_DIR=/run/user/1000 WAYLAND_DISPLAY=wayland-0 grim /tmp/screen.png 2>&1 && echo "screenshot: /tmp/screen.png"

#!/bin/bash
# Read-mostly probe for the phase-3 browser-control design (docs/workspaces.md).
# Starts ONE headless Firefox on a throwaway profile under /tmp, checks the WebDriver BiDi
# endpoint (random port, Host/Origin checks), then kills only that PID and removes the profile.
# Never touches the user's Firefox profile or running Firefox.
set -u
echo "== versions"
command -v firefox && firefox --version 2>/dev/null
for b in chromium geckodriver node npm websocat curl python3 bwrap socat nft; do
  printf '%-12s %s\n' "$b" "$(command -v $b || echo missing)"
done
echo "== disk"
df -h / /tmp /home 2>/dev/null | sort -u
echo "== user firefox processes (read only)"
pgrep -a -u "$(id -u)" firefox | cut -c1-160 || echo none
echo "== user profiles (names only)"
ls ~/.mozilla/firefox 2>/dev/null || ls ~/.config/mozilla/firefox 2>/dev/null || echo "no profile dir yet"
cat ~/.mozilla/firefox/profiles.ini 2>/dev/null | grep -E '^\[|^Name|^Path|^Default' | head -20
echo "== default browser"
xdg-settings get default-web-browser 2>/dev/null; xdg-mime query default x-scheme-handler/https 2>/dev/null

command -v firefox >/dev/null || exit 0
PROF=$(mktemp -d /tmp/ws-probe-ff.XXXXXX)
chmod 700 "$PROF"
echo "== start headless firefox, profile $PROF, port 0 (random)"
MOZ_HEADLESS=1 firefox --headless --no-remote -profile "$PROF" --remote-debugging-port 0 about:blank \
  >"$PROF/stdout.log" 2>&1 &
PID=$!
PORT=""
for i in $(seq 1 60); do
  if [ -f "$PROF/WebDriverBiDiServer.json" ]; then break; fi
  sleep 0.5
done
echo "-- profile files mentioning BiDi:"; ls -la "$PROF" | grep -i -E 'bidi|devtools' || true
if [ -f "$PROF/WebDriverBiDiServer.json" ]; then
  cat "$PROF/WebDriverBiDiServer.json"; echo
  PORT=$(grep -o '"ws_port"[^0-9]*[0-9]*' "$PROF/WebDriverBiDiServer.json" | grep -o '[0-9]*$')
fi
grep -i -E 'webdriver|listening|remote' "$PROF/stdout.log" | head -5
[ -z "$PORT" ] && PORT=$(grep -o '127.0.0.1:[0-9]*' "$PROF/stdout.log" | head -1 | cut -d: -f2)
echo "port=$PORT"
if [ -n "$PORT" ]; then
  echo "-- listening sockets for that port:"
  ss -ltnp 2>/dev/null | grep ":$PORT " || true
  WS=(-s -o /dev/null -w '%{http_code}\n' --max-time 3 -H 'Connection: Upgrade' -H 'Upgrade: websocket'
      -H 'Sec-WebSocket-Version: 13' -H 'Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==')
  printf 'handshake /session plain:          '; curl "${WS[@]}" "http://127.0.0.1:$PORT/session"
  printf 'handshake bad Host header:         '; curl "${WS[@]}" -H 'Host: evil.example:80' "http://127.0.0.1:$PORT/session"
  printf 'handshake with web Origin header:  '; curl "${WS[@]}" -H 'Origin: https://evil.example' "http://127.0.0.1:$PORT/session"
  printf 'plain GET / (json?):               '; curl -s --max-time 3 "http://127.0.0.1:$PORT/" | head -c 200; echo
  printf 'GET /json/version (CDP style):     '; curl -s -o /dev/null -w '%{http_code}\n' --max-time 3 "http://127.0.0.1:$PORT/json/version"
  IP=$(ip -4 -o addr show scope global | awk '{print $4}' | cut -d/ -f1 | head -1)
  printf 'reachable on %s:                   ' "$IP"; curl -s -o /dev/null -w '%{http_code}\n' --max-time 2 "http://$IP:$PORT/" || echo refused
fi
kill "$PID" 2>/dev/null; sleep 1; kill -9 "$PID" 2>/dev/null
wait "$PID" 2>/dev/null
rm -rf "$PROF"
echo "== done (probe firefox stopped, temp profile removed)"

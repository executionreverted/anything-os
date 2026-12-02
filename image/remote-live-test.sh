# Places a live (data-bound) weather tile the way render_ui would, then screenshots the desktop.
mkdir -p ~/artifacts/live-weather
cat > ~/artifacts/live-weather/view.json <<'EOF'
{
  "id": "live-weather",
  "title": "Istanbul weather",
  "size": "2x1",
  "source": {
    "url": "https://api.open-meteo.com/v1/forecast?latitude=41.01&longitude=28.98&current=temperature_2m,wind_speed_10m,relative_humidity_2m&timezone=auto",
    "every": 300
  },
  "spec": {
    "type": "Stack",
    "props": { "direction": "horizontal", "gap": 28 },
    "children": [
      { "type": "Metric", "props": { "label": "Temp", "value": "{{current.temperature_2m|round}}°" } },
      { "type": "Metric", "props": { "label": "Wind", "value": "{{current.wind_speed_10m|round}}" } },
      { "type": "Metric", "props": { "label": "Humidity", "value": "{{current.relative_humidity_2m}}%", "delta": "AT {{current.time|time}}" } }
    ]
  }
}
EOF
export XDG_RUNTIME_DIR=/run/user/1000
export WAYLAND_DISPLAY=$(cd /run/user/1000 && ls -t | grep -E '^wayland-[0-9]+$' | head -1)
sleep 6
grim /tmp/shot-desktop.png && echo "desktop screenshot taken"
grep -a "\[source\]" ~/.local/state/os-shell/*.log 2>/dev/null | tail -3
curl -s -m 10 "https://api.open-meteo.com/v1/forecast?latitude=41.01&longitude=28.98&current=temperature_2m" | head -c 200; echo

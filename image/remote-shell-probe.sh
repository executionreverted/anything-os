# Usage: bash remote-shell-probe.sh add|detail|remove
# Test tiles of this session: probe-inverse (tone inverse), probe-error (failing source),
# probe-detail (has a detail focus view), probe-short (fits its tile: must not open).
case "$1" in
add)
  mkdir -p ~/artifacts/probe-inverse ~/artifacts/probe-error
  cat > ~/artifacts/probe-inverse/view.json <<'J'
{"id":"probe-inverse","title":"Probe inverse","size":"2x1","tone":"inverse","spec":{"type":"Stack","props":{"direction":"horizontal","gap":24},"children":[{"type":"Metric","props":{"label":"Load","value":"42%"}},{"type":"Stack","props":{"gap":10},"children":[{"type":"Progress","props":{"label":"Disk","value":60}},{"type":"Badge","props":{"text":"ok"}},{"type":"Button","props":{"label":"Ping","prompt":"ping"}}]}]}}
J
  cat > ~/artifacts/probe-error/view.json <<'J'
{"id":"probe-error","title":"Probe error","size":"2x1","source":{"command":"echo broken >&2; exit 1","every":30},"spec":{"type":"Stack","props":{"direction":"horizontal","gap":24},"children":[{"type":"Metric","props":{"label":"Value","value":"{{value}}"}},{"type":"Progress","props":{"label":"Level","value":40}}]}}
J
  echo added ;;
detail)
  mkdir -p ~/artifacts/probe-detail ~/artifacts/probe-short
  cat > ~/artifacts/probe-detail/view.json <<'J'
{"id":"probe-detail","title":"Probe detail","size":"2x1","spec":{"type":"Metric","props":{"label":"Open tasks","value":"3"}},"detail":{"type":"Stack","props":{"gap":14},"children":[{"type":"Text","props":{"text":"Three tasks are open; the oldest has been waiting for two days."}},{"type":"List","props":{"items":["Renew the TLS certificate for the staging server","Reply to the landlord about the heating","Back up the photo library to the external disk"]}},{"type":"KeyValue","props":{"items":[{"key":"Oldest","value":"2 days"},{"key":"Due today","value":"1"}]}},{"type":"Button","props":{"label":"Plan my day","prompt":"Plan my day around the open tasks"}}]}}
J
  cat > ~/artifacts/probe-short/view.json <<'J'
{"id":"probe-short","title":"Probe short","size":"2x1","spec":{"type":"Text","props":{"text":"All good."}}}
J
  echo added ;;
remove)
  rm -rf ~/artifacts/probe-inverse ~/artifacts/probe-error ~/artifacts/probe-agent ~/artifacts/probe-agent2 ~/artifacts/probe-detail ~/artifacts/probe-short && echo removed ;;
esac

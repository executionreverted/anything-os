# Read-only: shell layout, artifact list, and recent shell log lines.
cat ~/artifacts/.layout.json; echo
ls ~/artifacts
grep -aE '\[canvas\]|\[inbox\]|panic|ERROR|WARN' ~/.local/state/os-shell.log | tail -n 15

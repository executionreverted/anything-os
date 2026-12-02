# Read-only: last agent/system lines of the shell log and the artifact list.
grep -aE '\[system\]|\[agent\]|\[canvas\]|\[prompt done\]|\[open\]|\[inbox\]' ~/.local/state/os-shell.log | tail -n 10 | cut -c1-220
ls ~/artifacts

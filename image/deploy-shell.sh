#!/bin/bash
# Builds os-shell and sends it over SSH to the running machine (Hyper-V VM or a laptop booted from USB).
# The os-session loop immediately restarts the closed shell with the new binary.
# Usage (as cnr in WSL): deploy-shell.sh <ip-or-host>
set -euo pipefail
HOST=${1:?usage: deploy-shell.sh <ip-or-host>}
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
BIN=/home/cnr/os-proto/target-linux/release/os-shell
# Development environment: the host key changes every time the image is rebuilt, so we do not record it.
PORT=${PORT:-22}
SSH_OPTS=(-i /home/cnr/.ssh/os_dev -o Port="$PORT" -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null -o LogLevel=ERROR -o ConnectTimeout=5)

bash "$HERE/build-shell-linux.sh"
scp "${SSH_OPTS[@]}" "$BIN" "cnr@$HOST:/tmp/os-shell.new"
ssh "${SSH_OPTS[@]}" "cnr@$HOST" 'sudo install -m 755 /tmp/os-shell.new /usr/local/bin/os-shell && pkill -x os-shell; sleep 3; pgrep -x os-shell >/dev/null && echo "os-shell restarted" || echo "WARNING: os-shell is not running"; tail -n 5 ~/.local/state/os-shell.log'

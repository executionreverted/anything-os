#!/bin/bash
# Runs a command on the development machine (VM or laptop). Usage: [PORT=2222] dev-ssh.sh <host> <command...>
HOST=${1:?host}; shift
PORT=${PORT:-22}
exec ssh -i /home/cnr/.ssh/os_dev -o Port="$PORT" -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null \
  -o LogLevel=ERROR -o ConnectTimeout=5 "cnr@$HOST" "$@"

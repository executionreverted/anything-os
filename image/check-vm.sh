#!/bin/bash
# Summarizes the state of the running development machine (VM/laptop). Usage: check-vm.sh <host>
HOST=${1:?host}
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
bash "$HERE/dev-ssh.sh" "$HOST" 'echo "== $(cat /etc/hostname) $(uname -r) $(uptime -p)"
systemctl is-active sshd NetworkManager hv_kvp_daemon os-health.timer | paste -sd" "
systemctl --failed --no-legend
os-health | jq -c "{render: .session.render_mode, shell: .session.os_shell_running, vulkan: .gpu.vulkan, drm: .gpu.drm_cards, ipv4: .network.ipv4, disk: .root_disk}"
grep -E "fps|os-session" ~/.local/state/os-shell.log | tail -n 6'

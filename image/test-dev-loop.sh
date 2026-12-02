#!/bin/bash
# Tests the development loop end to end (as root):
# boot in QEMU -> SSH -> os-health -> deploy-shell -> did os-session restart it -> shut down
set -u
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
export PORT=2222

bash "$HERE/run-qemu-dev.sh"
echo "== waiting for SSH"
for i in $(seq 1 60); do
  bash "$HERE/dev-ssh.sh" 127.0.0.1 true 2>/dev/null && break
  sleep 3
done

echo "== services"
bash "$HERE/dev-ssh.sh" 127.0.0.1 'systemctl is-active sshd NetworkManager hv_kvp_daemon os-health.timer; systemctl --failed --no-legend'
echo "== OSDROP"
bash "$HERE/dev-ssh.sh" 127.0.0.1 'findmnt -no SOURCE,TARGET /mnt/drop; ls /mnt/drop /mnt/drop/logs'
echo "== session (waiting 60 s, software Vulkan and TCG are slow)"
sleep 60
bash "$HERE/dev-ssh.sh" 127.0.0.1 'pgrep -a cage; pgrep -a os-shell; cat ~/.local/state/render-mode; tail -n 8 ~/.local/state/os-shell.log'
echo "== os-health"
bash "$HERE/dev-ssh.sh" 127.0.0.1 'os-health | jq -c "{session, failed_units, vulkan: .gpu.vulkan, drm: .gpu.drm_cards, ipv4: .network.ipv4}"'
echo "== deploy"
sudo -u cnr env PORT=2222 bash "$HERE/deploy-shell.sh" 127.0.0.1

bash "$HERE/run-qemu-dev.sh" stop
